//! Tokenizer and sequence parser for tmux command text and argument words.

use crate::error::{Error, Result};
use std::str::from_utf8;

const fn is_space(c: u8) -> bool {
    return c == b' ' || c == b'\t';
}

const fn is_word_separator(c: u8, started: bool) -> bool {
    return matches!(c, b'\n' | b';' | b'}') || (c == b'{' && !started);
}

const fn is_sequence_invalid(c: u8, word_started: bool) -> bool {
    return matches!(c, b'}' | b'\n') || (c == b'{' && !word_started);
}

// An unquoted `#` at the start of a word begins a comment running to the end of the text.
const fn is_word_comment(c: u8, quote: u8, started: bool) -> bool {
    return c == b'#' && quote == 0 && !started;
}

const fn toggle_quote(c: u8, quote: u8) -> (u8, bool) {
    if c == b'\'' && quote != b'"' {
        if quote == b'\'' {
            return (0, true);
        }
        return (b'\'', true);
    } else if c == b'"' && quote != b'\'' {
        if quote == b'"' {
            return (0, true);
        }
        return (b'"', true);
    }
    return (quote, false);
}

const fn map_escape_char(c: u8) -> Option<u8> {
    match c {
        b'n' => return Some(b'\n'),
        b'r' => return Some(b'\r'),
        b't' => return Some(b'\t'),
        b'b' => return Some(0x08),
        b'f' => return Some(0x0c),
        b'v' => return Some(0x0b),
        b'a' => return Some(0x07),
        b'e' => return Some(0x1b),
        b's' => return Some(b' '),
        b'\n' => return None,
        _ => return Some(c),
    }
}

fn parse_octal_escape(bytes: &[u8], next: usize) -> Result<(u8, usize)> {
    let d0 = bytes.get(next).copied();
    let d1 = bytes.get(next.saturating_add(1)).copied();
    let d2 = bytes.get(next.saturating_add(2)).copied();

    match (d0, d1, d2) {
        (Some(c0), Some(c1), Some(c2))
            if c0.is_ascii_digit()
                && c0 <= b'7'
                && c1.is_ascii_digit()
                && c1 <= b'7'
                && c2.is_ascii_digit()
                && c2 <= b'7' =>
        {
            if c0 > b'3' {
                return Err(Error::InvalidArgument(
                    "unsupported or malformed tmux command text".to_string(),
                ));
            }
            let val = (c0 - b'0') * 64 + (c1 - b'0') * 8 + (c2 - b'0');
            if val == 0 {
                return Err(Error::InvalidArgument(
                    "unsupported or malformed tmux command text".to_string(),
                ));
            }
            return Ok((val, next.saturating_add(2)));
        }
        _ => {
            return Err(Error::InvalidArgument(
                "unsupported or malformed tmux command text".to_string(),
            ));
        }
    }
}

fn parse_escape(bytes: &[u8], i: usize) -> Result<(Option<u8>, usize)> {
    let next = i.saturating_add(1);
    let Some(&c) = bytes.get(next) else {
        return Err(Error::InvalidArgument(
            "unsupported or malformed tmux command text".to_string(),
        ));
    };

    if c.is_ascii_digit() && c <= b'7' {
        let (val, next_pos) = parse_octal_escape(bytes, next)?;
        return Ok((Some(val), next_pos));
    }
    return Ok((map_escape_char(c), next));
}

/// Decodes tmux's serialized argument form without evaluating any variable, format, or command.
///
/// Unrecognized syntax fails closed; callers retain original payloads when semantic decoding is impossible.
pub(crate) fn parse_words(text: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some((word, next)) = next_word(rest)? {
        words.push(word);
        rest = next;
    }
    return Ok(words);
}

/// Like [`parse_words`], keeping each word's bytes, which octal escapes may leave non-UTF-8.
pub(crate) fn parse_byte_words(text: &str) -> Result<Vec<Vec<u8>>> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some((word, next)) = next_byte_word(rest)? {
        words.push(word);
        rest = next;
    }
    return Ok(words);
}

/// Decodes one word without inspecting the remaining command or evaluating expansions.
/// The returned remainder is an exact suffix, including its delimiter whitespace.
pub(crate) fn next_word(text: &str) -> Result<Option<(String, &str)>> {
    let Some((word, rest)) = next_byte_word(text)? else {
        return Ok(None);
    };
    let word = String::from_utf8(word).map_err(|source| {
        return Error::invalid_argument_source("invalid utf-8 word", source);
    })?;
    return Ok(Some((word, rest)));
}

fn next_byte_word(text: &str) -> Result<Option<(Vec<u8>, &str)>> {
    let bytes = text.as_bytes();
    let mut current = Vec::new();
    let mut quote = 0u8;
    let mut started = false;
    let mut fresh = true;

    let mut i = 0;

    while i < bytes.len() {
        let Some(&c) = bytes.get(i) else {
            break;
        };

        if quote == 0 && is_space(c) {
            if started {
                return Ok(Some((current, text.get(i..).ok_or_else(malformed)?)));
            }

            fresh = true;
            i = i.saturating_add(1);
            continue;
        }

        if is_word_comment(c, quote, started) {
            return Ok(None);
        }

        if quote == 0 && is_word_separator(c, started) {
            return Err(Error::InvalidArgument(
                "unsupported or malformed tmux command text".to_string(),
            ));
        }

        let (next_quote, changed) = toggle_quote(c, quote);
        if changed {
            quote = next_quote;
            started = true;
            fresh = true;
            i = i.saturating_add(1);
            continue;
        }

        if c == b'\\' && quote != b'\'' {
            let (bval, next) = parse_escape(bytes, i)?;
            if let Some(b) = bval {
                current.push(b);
                started = true;
            }

            fresh = false;
            i = next.saturating_add(1);
            continue;
        }

        if c == 0
            || (quote != b'\''
                && ((c == b'$'
                    && bytes.get(i.saturating_add(1)).is_some_and(|next| {
                        return *next == b'{' || *next == b'_' || next.is_ascii_alphabetic();
                    }))
                    || (c == b'~' && fresh)))
        {
            return Err(Error::InvalidArgument(
                "unsupported or malformed tmux command text".to_string(),
            ));
        }

        current.push(c);
        started = true;
        fresh = false;
        i = i.saturating_add(1);
    }

    if quote != 0 {
        return Err(Error::InvalidArgument(
            "unsupported or malformed tmux command text".to_string(),
        ));
    }

    if started {
        return Ok(Some((current, "")));
    }

    return Ok(None);
}

fn sequence_part(bytes: &[u8], start: usize, end: usize) -> Result<&str> {
    let part = bytes.get(start..end).ok_or_else(malformed)?;

    let mut lo = 0;
    while part.get(lo).is_some_and(|&c| return is_space(c)) {
        lo = lo.saturating_add(1);
    }
    let mut hi = part.len();

    while hi > lo && part.get(hi - 1).is_some_and(|&c| return is_space(c)) {
        let mut backslashes = 0usize;

        let mut idx = hi - 1;

        while idx > lo && part.get(idx - 1) == Some(&b'\\') {
            backslashes = backslashes.saturating_add(1);
            idx -= 1;
        }
        if backslashes % 2 == 1 {
            break;
        }
        hi -= 1;
    }
    let trimmed = part.get(lo..hi).ok_or_else(malformed)?;

    return from_utf8(trimmed).map_err(|source| {
        return Error::invalid_argument_source("invalid utf-8 sequence", source);
    });
}

fn malformed() -> Error {
    return Error::InvalidArgument("unsupported or malformed tmux command text".to_string());
}

/// Splits tmux command text on unquoted `;` separators into individual command strings.
///
/// An escaped `\;` is a literal semicolon inside an argument, matching tmux's parser.
pub(crate) fn split_sequence(text: &str) -> Result<Vec<String>> {
    return split_sequence_with(text, false);
}

/// Splits list-keys payloads, whose unquoted `\;` also separates commands.
pub(crate) fn split_binding_sequence(text: &str) -> Result<Vec<String>> {
    return split_sequence_with(text, true);
}

fn split_sequence_with(text: &str, escaped_separator: bool) -> Result<Vec<String>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut end = bytes.len();
    let mut quote = 0u8;
    let mut word_started = false;

    let mut i = 0;

    while let Some(&c) = bytes.get(i) {
        if is_word_comment(c, quote, word_started) {
            end = i;
            break;
        }

        if quote == 0 {
            if is_sequence_invalid(c, word_started) {
                return Err(malformed());
            }

            let escaped = escaped_separator && c == b'\\' && bytes.get(i + 1) == Some(&b';');

            if c == b';' || escaped {
                let part = sequence_part(bytes, start, i)?;
                if part.is_empty() {
                    return Err(malformed());
                }
                out.push(part.to_string());
                start = i + if escaped { 2 } else { 1 };
                i = start;
                word_started = false;
                continue;
            }
        }

        if c == b'\\' && quote != b'\'' {
            if i.saturating_add(1) >= bytes.len() {
                return Err(malformed());
            }
            i = i.saturating_add(2);
            word_started = true;
            continue;
        }

        quote = toggle_quote(c, quote).0;
        word_started = quote != 0 || !is_space(c);
        i = i.saturating_add(1);
    }

    if quote != 0 {
        return Err(malformed());
    }

    let part = sequence_part(bytes, start, end)?;
    if !part.is_empty() {
        out.push(part.to_string());
    }

    return Ok(out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_words_basic() {
        let words = parse_words("new-session -d -s dev").unwrap();
        assert_eq!(words, vec!["new-session", "-d", "-s", "dev"]);
    }

    #[test]
    fn test_parse_words_quotes() {
        let words = parse_words(r#"send-keys -t dev "hello world" 'foo bar'"#).unwrap();
        assert_eq!(
            words,
            vec!["send-keys", "-t", "dev", "hello world", "foo bar"]
        );
    }

    #[test]
    fn test_parse_words_escapes() {
        let words = parse_words(r#"display-message "line1\nline2""#).unwrap();
        assert_eq!(words, vec!["display-message", "line1\nline2"]);
    }

    #[test]
    fn test_split_sequence_basic() {
        let seq = split_sequence("new-session -d ; split-window -h ; select-pane -t 0").unwrap();
        assert_eq!(
            seq,
            vec!["new-session -d", "split-window -h", "select-pane -t 0"]
        );
    }

    #[test]
    fn test_split_sequence_escaped_semicolon_is_literal() {
        let seq = split_sequence(r"display -p a\;b").unwrap();
        assert_eq!(seq, vec![r"display -p a\;b"]);
        assert_eq!(parse_words(&seq[0]).unwrap(), vec!["display", "-p", "a;b"]);
    }

    #[test]
    fn test_comments_end_command_text() {
        let seq = split_sequence("display -p x # comment ; ignored").unwrap();
        assert_eq!(seq, vec!["display -p x"]);
        assert_eq!(parse_words("x # comment").unwrap(), vec!["x"]);
        assert_eq!(parse_words("x#literal").unwrap(), vec!["x#literal"]);
        assert_eq!(parse_words("\"#literal\"").unwrap(), vec!["#literal"]);
    }

    #[test]
    fn test_parse_words_named_escapes() {
        assert_eq!(parse_words(r"\e").unwrap(), vec!["\x1b"]);
        assert_eq!(parse_words(r"\s").unwrap(), vec![" "]);
        assert_eq!(parse_words(r"\q").unwrap(), vec!["q"]);
    }

    #[test]
    fn test_split_sequence_rejects_malformed_text() {
        for text in ["{display}", "x ; ; y", "x \"unterminated", "x\ny"] {
            assert!(split_sequence(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn test_split_sequence_quoted_semicolon() {
        let seq = split_sequence(r#"bind-key x send-keys "echo 1; echo 2""#).unwrap();
        assert_eq!(seq, vec![r#"bind-key x send-keys "echo 1; echo 2""#]);
    }

    #[test]
    fn next_word_preserves_raw_payload_suffix() {
        let text = " \t-T \"équipe\" \tC-x  { display-message $VALUE }";
        let (flag, rest) = next_word(text).unwrap().unwrap();
        assert_eq!(flag, "-T");
        assert_eq!(rest, " \"équipe\" \tC-x  { display-message $VALUE }");
        let (table, rest) = next_word(rest).unwrap().unwrap();
        assert_eq!(table, "équipe");
        assert_eq!(rest, " \tC-x  { display-message $VALUE }");
        let (key, payload) = next_word(rest).unwrap().unwrap();
        assert_eq!(key, "C-x");
        assert_eq!(payload, "  { display-message $VALUE }");
        assert!(next_word(payload).is_err());
    }

    #[test]
    fn next_word_distinguishes_empty_words_from_absence() {
        assert_eq!(next_word(" \t# comment $VALUE").unwrap(), None);
        assert_eq!(next_word(" \t").unwrap(), None);
        assert_eq!(next_word("").unwrap(), None);
        assert_eq!(
            next_word("'' \tmore").unwrap(),
            Some((String::new(), " \tmore"))
        );
        assert_eq!(next_word("\"\"").unwrap(), Some((String::new(), "")));
    }

    #[test]
    fn next_word_decodes_literal_keys_without_evaluation() {
        assert_eq!(
            next_word(r"\; payload").unwrap(),
            Some((";".into(), " payload"))
        );
        assert_eq!(
            next_word(r#""M-\"" payload"#).unwrap(),
            Some(("M-\"".into(), " payload"))
        );
        assert_eq!(
            next_word(r"\303\251 rest").unwrap(),
            Some(("é".into(), " rest"))
        );
        assert_eq!(
            next_word("'$VALUE ~' rest").unwrap(),
            Some(("$VALUE ~".into(), " rest"))
        );
        assert_eq!(
            next_word(r"\$VALUE rest").unwrap(),
            Some(("$VALUE".into(), " rest"))
        );
        assert_eq!(
            next_word("a#literal").unwrap(),
            Some(("a#literal".into(), ""))
        );
    }

    #[test]
    fn next_word_rejects_expansion_and_malformed_text() {
        for text in [
            "$VALUE",
            "${VALUE}",
            "\"$VALUE\"",
            "~user",
            "\"~user\"",
            "{display}",
            ";",
            "\n",
            "unterminated'",
            "dangling\\",
            r"\000",
            r"\400",
            r"\12",
            r"\377",
            "nul\0byte",
        ] {
            assert!(next_word(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn binding_sequence_splits_both_native_separator_forms() {
        let text = r#" display -p "é;λ" \; send-keys 'a\;b' ; display -p \; "#;
        assert_eq!(
            split_binding_sequence(text).unwrap(),
            vec![r#"display -p "é;λ""#, r"send-keys 'a\;b'", "display -p"],
        );
        assert_eq!(
            split_binding_sequence(r"display -p a\\; display -p b").unwrap(),
            vec![r"display -p a\\", "display -p b"],
        );
        assert_eq!(
            split_binding_sequence(r"display -p a\\\; display -p b").unwrap(),
            vec![r"display -p a\\", "display -p b"],
        );
        assert_eq!(
            split_binding_sequence("display -p x # ignored \\; display").unwrap(),
            vec!["display -p x"],
        );
    }

    #[test]
    fn binding_sequence_keeps_unsupported_payloads_undecoded() {
        for text in ["display $VALUE", "display ~user"] {
            let parts = split_binding_sequence(text).unwrap();
            assert_eq!(parts, vec![text]);
            assert!(parse_words(&parts[0]).is_err());
        }

        for text in [
            "{ display -p x }",
            "display ; ; next",
            r"display \; \; next",
            "display 'unfinished",
            "display\\",
            "display\nnext",
        ] {
            assert!(split_binding_sequence(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn mid_word_open_brace_is_literal_while_leading_open_and_close_reject() {
        for (input, want) in [
            (
                "display-message -p a{b",
                vec!["display-message", "-p", "a{b"],
            ),
            ("display-message -p a{", vec!["display-message", "-p", "a{"]),
            (
                "display-message -p \"\"{b",
                vec!["display-message", "-p", "{b"],
            ),
        ] {
            let parts = split_sequence(input).unwrap();
            assert_eq!(parts.len(), 1);
            assert_eq!(parse_words(&parts[0]).unwrap(), want);
        }

        for bad in [
            "display-message -p {b",
            "display-message -p a}b",
            "display-message -p }b",
        ] {
            assert!(next_word(bad).is_ok());
            assert!(parse_words(bad).is_err(), "accepted {bad:?}");
            assert!(split_sequence(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn sequence_split_preserves_escaped_trailing_whitespace() {
        let seq = split_sequence(r"display-message -p a\ ; display-message -p y").unwrap();
        assert_eq!(seq, vec![r"display-message -p a\ ", "display-message -p y"]);
        assert_eq!(
            parse_words(&seq[0]).unwrap(),
            vec!["display-message", "-p", "a "]
        );

        let extra_space = split_sequence(r"display-message -p a\  ; display-message -p y").unwrap();
        assert_eq!(
            extra_space,
            vec![r"display-message -p a\ ", "display-message -p y"]
        );

        let escaped_tab = split_sequence("display-message -p a\\\t; display-message -p y").unwrap();
        assert_eq!(
            escaped_tab,
            vec!["display-message -p a\\\t", "display-message -p y"]
        );
        assert_eq!(
            parse_words(&escaped_tab[0]).unwrap(),
            vec!["display-message", "-p", "a\t"]
        );

        let escaped_backslash =
            split_sequence(r"display-message -p a\\ ; display-message -p y").unwrap();
        assert_eq!(
            escaped_backslash,
            vec![r"display-message -p a\\", "display-message -p y"]
        );
        assert_eq!(
            parse_words(&escaped_backslash[0]).unwrap(),
            vec!["display-message", "-p", r"a\"]
        );

        let three_backslashes =
            split_sequence(r"display-message -p a\\\ ; display-message -p y").unwrap();
        assert_eq!(
            three_backslashes,
            vec![r"display-message -p a\\\ ", "display-message -p y"]
        );
        assert_eq!(
            parse_words(&three_backslashes[0]).unwrap(),
            vec!["display-message", "-p", r"a\ "]
        );

        let at_eof = split_sequence(r"display-message -p a\ ").unwrap();
        assert_eq!(at_eof, vec![r"display-message -p a\ "]);
        assert_eq!(
            parse_words(&at_eof[0]).unwrap(),
            vec!["display-message", "-p", "a "]
        );

        let binding =
            split_binding_sequence(r"display-message -p a\ \; display-message -p y").unwrap();
        assert_eq!(
            binding,
            vec![r"display-message -p a\ ", "display-message -p y"]
        );
    }
}
