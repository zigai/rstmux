//! Argument validation, escaping, and quoting for tmux commands.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::str::from_utf8;

use crate::error::{Error, Result};

/// Escapes only the special trailing-semicolon rule in tmux command arguments.
///
/// It is NOT shell quoting. Already-present backslashes are preserved.
#[must_use]
pub(crate) fn escape_argv(s: impl AsRef<OsStr>) -> OsString {
    let s = s.as_ref();
    if let Some(prefix) = s.as_bytes().strip_suffix(b";") {
        let mut out = OsString::from_vec(prefix.to_vec());
        out.push(r"\;");
        return out;
    }
    return s.to_os_string();
}

/// Checks whether a string is valid for tmux arguments (contains no embedded NUL bytes).
#[must_use]
pub(crate) fn valid_string(s: &str) -> bool {
    return !s.contains('\0');
}

pub(crate) fn valid_session_name(name: &str) -> bool {
    return !name.is_empty()
        && !name
            .bytes()
            .any(|byte| return byte < b' ' || byte == 0x7f || matches!(byte, b':' | b'.' | b'\\'));
}

pub(crate) fn valid_window_name(s: &str) -> bool {
    return !s
        .chars()
        .any(|c| return c == '\\' || c < ' ' || c == '\u{7f}');
}

/// Checks whether a path contains embedded NUL bytes.
#[must_use]
pub(crate) fn path_contains_nul(path: &Path) -> bool {
    #[cfg(unix)]
    {
        return path.as_os_str().as_bytes().contains(&0);
    }
    #[cfg(not(unix))]
    {
        return path.to_string_lossy().contains('\0');
    }
}

/// Checks whether a command name consists of valid tmux command characters.
#[must_use]
pub(crate) fn valid_command_name(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => {}
        _ => return false,
    }

    return chars.all(|c| return c.is_ascii_alphanumeric() || c == '-' || c == '_');
}

/// Escapes `#` in format strings so tmux does not interpret them as format variables.
#[must_use]
pub(crate) fn literal_format(s: &str) -> String {
    return s.replace('#', "#{a:35}");
}

/// Escapes `#` and `%` for commands that expand both tmux formats and `strftime`.
#[must_use]
pub(crate) fn literal_time_format(s: &str) -> String {
    return literal_format(s).replace('%', "%%");
}

// tmux's client sends a command's arguments in one 16 KiB message, which also carries its
// framing, and its server rejects a command with more than 1000 arguments.
const CLIENT_COMMAND_BYTES: usize = 12 << 10;
const CLIENT_COMMAND_ARGS: usize = 1000;

/// Whether one tmux client invocation can send these command arguments.
pub(crate) fn fits_client_command(args: &[OsString]) -> bool {
    let bytes = args.iter().fold(0usize, |size, arg| {
        return size.saturating_add(arg.len()).saturating_add(1);
    });
    return args.len() <= CLIENT_COMMAND_ARGS && bytes <= CLIENT_COMMAND_BYTES;
}

/// Protects literal native bytes, such as a path, from tmux format expansion.
pub(crate) fn literal_format_os(value: &OsStr) -> Result<OsString> {
    let bytes = value.as_bytes();
    if bytes.contains(&0) {
        return Err(Error::InvalidArgument("value contains NUL".to_string()));
    }
    if !bytes.contains(&b'#') {
        return Ok(value.to_owned());
    }
    let mut out = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        if byte == b'#' {
            out.extend_from_slice(b"#{a:35}");
        } else {
            out.push(byte);
        }
    }
    return Ok(OsString::from_vec(out));
}

// Printable ASCII passes through inside double quotes except the bytes tmux's parser
// interprets there: `"` and `\` delimit and escape, `$` and `` ` `` expand, and `~`
// expands at the start of a word even when quoted. Everything else is octal-escaped.
const fn is_safe_quote_byte(b: u8) -> bool {
    return matches!(b, 0x20..=0x7e) && !matches!(b, b'"' | b'\\' | b'$' | b'`' | b'~');
}

/// A shared destination for command serialization and exact encoded-size counting.
pub(crate) trait CommandTextSink {
    fn append(&mut self, text: &str) -> Result<()>;
    fn append_octal(&mut self, byte: u8) -> Result<()>;
}

impl CommandTextSink for String {
    fn append(&mut self, text: &str) -> Result<()> {
        self.push_str(text);
        return Ok(());
    }

    fn append_octal(&mut self, byte: u8) -> Result<()> {
        self.push('\\');
        for shift in [6, 3, 0] {
            self.push(char::from(b'0' + ((byte >> shift) & 7)));
        }
        return Ok(());
    }
}

impl CommandTextSink for usize {
    fn append(&mut self, text: &str) -> Result<()> {
        *self = self.checked_add(text.len()).ok_or_else(|| {
            return Error::InvalidArgument("encoded command text length overflow".to_string());
        })?;
        return Ok(());
    }

    fn append_octal(&mut self, _byte: u8) -> Result<()> {
        *self = self.checked_add(4).ok_or_else(|| {
            return Error::InvalidArgument("encoded command text length overflow".to_string());
        })?;
        return Ok(());
    }
}

/// Appends a quoted native argument, copying safe ASCII spans without conversion.
pub(crate) fn append_quoted_command_text(out: &mut impl CommandTextSink, s: &OsStr) -> Result<()> {
    let bytes = s.as_bytes();

    out.append("\"")?;
    let mut start = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        if is_safe_quote_byte(byte) {
            continue;
        }
        if byte == 0 {
            return Err(Error::InvalidArgument(
                "NUL in tmux command text".to_string(),
            ));
        }
        let span = bytes.get(start..index).ok_or_else(|| {
            return Error::InvalidArgument("invalid command quote span".to_string());
        })?;
        out.append(from_utf8(span).map_err(|source| {
            return Error::invalid_argument_source("non-ASCII command quote span", source);
        })?)?;
        out.append_octal(byte)?;
        start = index + 1;
    }

    let span = bytes.get(start..).ok_or_else(|| {
        return Error::InvalidArgument("invalid command quote span".to_string());
    })?;
    out.append(from_utf8(span).map_err(|source| {
        return Error::invalid_argument_source("non-ASCII command quote span", source);
    })?)?;
    return out.append("\"");
}

#[cfg(test)]
/// Quotes and escapes a string for safe inclusion in tmux command text.
///
/// Non-safe characters are escaped using octal notation `\ooo`. Embedded NUL bytes return an error.
pub(crate) fn quote_command_text(s: impl AsRef<OsStr>) -> Result<String> {
    let mut out = String::new();
    append_quoted_command_text(&mut out, s.as_ref())?;
    return Ok(out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::parse_words;
    use std::fmt::Write;

    #[test]
    fn quoted_native_bytes_match_counted_output() {
        let bytes: Vec<u8> = (1..=255).collect();

        let mut expected = String::from("\"");
        for &byte in &bytes {
            if (0x20..=0x7e).contains(&byte) && !b"\"\\$`~".contains(&byte) {
                expected.push(char::from(byte));
            } else {
                assert!(write!(&mut expected, "\\{byte:03o}").is_ok());
            }
        }

        expected.push('"');
        let mut result = String::new();
        let mut count = 0usize;
        let input = OsStr::from_bytes(&bytes);
        append_quoted_command_text(&mut result, input).unwrap();
        append_quoted_command_text(&mut count, input).unwrap();
        assert_eq!(result, expected);
        assert_eq!(count, expected.len());
        assert!(
            append_quoted_command_text(&mut String::new(), OsStr::from_bytes(b"x\0y")).is_err()
        );
    }

    #[test]
    fn test_escape_argv() {
        assert_eq!(escape_argv("list-panes"), "list-panes");
        assert_eq!(escape_argv("foo;"), r"foo\;");
        assert_eq!(escape_argv(r"foo\;"), r"foo\\;");
        assert_eq!(escape_argv(""), "");
    }

    #[test]
    fn test_valid_string() {
        assert!(valid_string("hello world"));
        assert!(!valid_string("hello\0world"));
    }

    #[test]
    fn test_valid_command_name() {
        assert!(valid_command_name("new-session"));
        assert!(valid_command_name("split_window"));
        assert!(!valid_command_name(""));
        assert!(!valid_command_name("123cmd"));
        assert!(!valid_command_name("cmd with space"));
    }

    #[test]
    fn test_literal_format() {
        assert_eq!(literal_format("pane #1"), "pane #{a:35}1");
        assert_eq!(
            literal_time_format("Progress: %d%% #{session_name}"),
            "Progress: %%d%%%% #{a:35}{session_name}"
        );
    }

    #[test]
    fn test_quote_command_text() {
        let quoted = quote_command_text("hello world").unwrap();
        assert_eq!(quoted, r#""hello world""#);
        assert_eq!(quote_command_text("~$").unwrap(), r#""\176\044""#);
        assert!(quote_command_text("bad\0nul").is_err());
    }

    #[test]
    fn quoted_text_round_trips_through_the_command_parser() {
        for text in [
            "",
            "a b",
            "a\tb\n",
            r#";'"\$#{}[]"#,
            "\\;",
            "--",
            "${HOME}",
            "$(touch never)",
            "`date`",
            "~",
            "~/file",
            "~root",
            "caf\u{e9}",
        ] {
            let quoted = quote_command_text(text).unwrap();
            assert!(!quoted.contains('~'), "{quoted}");
            assert_eq!(parse_words(&quoted).unwrap(), vec![text]);
        }
    }

    #[test]
    fn native_paths_preserve_bytes_in_argv_and_command_text() {
        let path = OsStr::from_bytes(b"/native/\xff\\;");
        assert_eq!(escape_argv(path).as_bytes(), b"/native/\xff\\\\;");
        assert_eq!(quote_command_text(path).unwrap(), r#""/native/\377\134;""#);
        assert!(quote_command_text(OsStr::from_bytes(b"bad\0path")).is_err());
    }

    #[test]
    fn literal_path_formats_preserve_non_utf8_bytes() {
        let path = OsStr::from_bytes(b"/native/\xff#{pane_id}#");
        assert_eq!(
            literal_format_os(path).unwrap().as_bytes(),
            b"/native/\xff#{a:35}{pane_id}#{a:35}"
        );
        assert!(literal_format_os(OsStr::from_bytes(b"x\0#")).is_err());
    }
}
