//! Argument validation, escaping, and quoting for tmux commands.

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::error::{Error, Result};

/// Escapes only the special trailing-semicolon rule in tmux command arguments.
///
/// It is NOT shell quoting. Already-present backslashes are preserved.
#[must_use]
pub(crate) fn escape_argv(s: &str) -> String {
    if let Some(prefix) = s.strip_suffix(';') {
        let mut out = String::with_capacity(s.len() + 1);
        out.push_str(prefix);
        out.push_str(r"\;");
        return out;
    }
    return s.to_string();
}

/// Checks whether a string is valid for tmux arguments (contains no embedded NUL bytes).
#[must_use]
pub(crate) fn valid_string(s: &str) -> bool {
    return !s.contains('\0');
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

/// Validates that a path is free of NUL bytes and valid UTF-8, returning a string slice.
pub(crate) fn path_to_str<'path>(path: &'path Path, field: &'static str) -> Result<&'path str> {
    if path_contains_nul(path) {
        return Err(Error::InvalidArgument(format!("{field} contains NUL")));
    }
    return path
        .to_str()
        .ok_or_else(|| return Error::InvalidArgument(format!("{field} is not valid UTF-8")));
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

// Printable ASCII passes through inside double quotes except the bytes tmux's parser
// interprets there: `"` and `\` delimit and escape, `$` and `` ` `` expand, and `~`
// expands at the start of a word even when quoted. Everything else is octal-escaped.
const fn is_safe_quote_byte(b: u8) -> bool {
    return matches!(b, 0x20..=0x7e) && !matches!(b, b'"' | b'\\' | b'$' | b'`' | b'~');
}

/// Quotes and escapes a string for safe inclusion in tmux command text.
///
/// Non-safe characters are escaped using octal notation `\ooo`. Embedded NUL bytes return an error.
pub(crate) fn quote_command_text(s: &str) -> Result<String> {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');

    for &b in s.as_bytes() {
        if b == 0 {
            return Err(Error::InvalidArgument(
                "NUL in tmux command text".to_string(),
            ));
        }

        if is_safe_quote_byte(b) {
            out.push(b as char);
        } else {
            out.push('\\');
            for shift in [6, 3, 0] {
                out.push(char::from(b'0' + ((b >> shift) & 7)));
            }
        }
    }

    out.push('"');
    return Ok(out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::parse_words;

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
}
