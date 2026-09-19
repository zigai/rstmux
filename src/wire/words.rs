//! Tokenizer and sequence parser for tmux command text and argument words.

use crate::error::{Error, Result};
use std::str::from_utf8;

const fn is_space(c: u8) -> bool {
    return c == b' ' || c == b'\t';
}

const fn is_word_separator(c: u8) -> bool {
    return matches!(c, b'\n' | b';' | b'{' | b'}');
}

const fn is_sequence_invalid(c: u8) -> bool {
    return matches!(c, b'{' | b'}' | b'\n');
}

const fn toggle_quote(c: u8, quote: u8) -> (u8, bool) {
    if c == b'\'' && quote != b'"' {
        if quote == b'\'' {
            return (0, true);
        } else {
            return (b'\'', true);
        }
    } else if c == b'"' && quote != b'\'' {
        if quote == b'"' {
            return (0, true);
        } else {
            return (b'"', true);
        }
    } else {
        return (quote, false);
    }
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
            let val = (c0 - b'0') as u16 * 64 + (c1 - b'0') as u16 * 8 + (c2 - b'0') as u16;
            if val == 0 || val > 255 {
                return Err(Error::InvalidArgument(
                    "unsupported or malformed tmux command text".to_string(),
                ));
            }
            return Ok((val as u8, next.saturating_add(2)));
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
    } else {
        return Ok((map_escape_char(c), next));
    }
}

/// Decodes tmux's serialized argument form without evaluating any variable, format, or command.
///
/// Unrecognized syntax fails closed; callers retain original payloads when semantic decoding is impossible.
pub(crate) fn parse_words(text: &str) -> Result<Vec<String>> {
    let bytes = text.as_bytes();
    let mut words = Vec::new();
    let mut current = Vec::new();
    let mut quote = 0u8;
    let mut started = false;

    let mut i = 0;
    while i < bytes.len() {
        let Some(&c) = bytes.get(i) else {
            break;
        };

        if quote == 0 && is_space(c) {
            if started {
                let s = String::from_utf8(current)
                    .map_err(|_| return Error::InvalidArgument("invalid utf-8 word".to_string()))?;
                words.push(s);
                current = Vec::new();
                started = false;
            }
            i = i.saturating_add(1);
            continue;
        }

        if quote == 0 && is_word_separator(c) {
            return Err(Error::InvalidArgument(
                "unsupported or malformed tmux command text".to_string(),
            ));
        }

        let (next_quote, changed) = toggle_quote(c, quote);
        if changed {
            quote = next_quote;
            started = true;
            i = i.saturating_add(1);
            continue;
        }

        if c == b'\\' && quote != b'\'' {
            let (bval, next) = parse_escape(bytes, i)?;
            if let Some(b) = bval {
                current.push(b);
                started = true;
            }
            i = next.saturating_add(1);
            continue;
        }

        if c == 0 {
            return Err(Error::InvalidArgument(
                "unsupported or malformed tmux command text".to_string(),
            ));
        }

        current.push(c);
        started = true;
        i = i.saturating_add(1);
    }

    if quote != 0 {
        return Err(Error::InvalidArgument(
            "unsupported or malformed tmux command text".to_string(),
        ));
    }

    if started {
        let s = String::from_utf8(current)
            .map_err(|_| return Error::InvalidArgument("invalid utf-8 word".to_string()))?;
        words.push(s);
    }

    return Ok(words);
}

fn is_sequence_separator(bytes: &[u8], i: usize) -> (usize, bool) {
    if bytes.get(i) == Some(&b';') {
        return (0, true);
    }
    if bytes.get(i) == Some(&b'\\') && bytes.get(i.saturating_add(1)) == Some(&b';') {
        return (1, true);
    }
    return (0, false);
}

/// Splits a compound tmux command string separated by semicolons into individual command strings.
pub(crate) fn split_sequence(text: &str) -> Result<Vec<String>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut quote = 0u8;

    let mut i = 0;
    while i < bytes.len() {
        let Some(&c) = bytes.get(i) else {
            break;
        };

        if quote == 0 {
            if is_sequence_invalid(c) {
                return Err(Error::InvalidArgument(
                    "unsupported or malformed tmux command text".to_string(),
                ));
            }

            let (adv, is_sep) = is_sequence_separator(bytes, i);
            if is_sep {
                let part_slice = bytes.get(start..i).ok_or_else(|| {
                    return Error::InvalidArgument(
                        "unsupported or malformed tmux command text".to_string(),
                    );
                })?;
                let part_str = from_utf8(part_slice)
                    .map_err(|_| {
                        return Error::InvalidArgument("invalid utf-8 sequence".to_string());
                    })?
                    .trim();

                if part_str.is_empty() {
                    return Err(Error::InvalidArgument(
                        "unsupported or malformed tmux command text".to_string(),
                    ));
                }

                out.push(part_str.to_string());
                let next_i = i.saturating_add(adv);
                start = next_i.saturating_add(1);
                i = start;
                continue;
            }
        }

        if c == b'\\' && quote != b'\'' {
            if i.saturating_add(1) >= bytes.len() {
                return Err(Error::InvalidArgument(
                    "unsupported or malformed tmux command text".to_string(),
                ));
            }
            i = i.saturating_add(2);
            continue;
        }

        let (next_quote, _) = toggle_quote(c, quote);
        quote = next_quote;
        i = i.saturating_add(1);
    }

    if quote != 0 {
        return Err(Error::InvalidArgument(
            "unsupported or malformed tmux command text".to_string(),
        ));
    }

    if let Some(remaining_slice) = bytes.get(start..) {
        let remaining_str = from_utf8(remaining_slice)
            .map_err(|_| return Error::InvalidArgument("invalid utf-8 sequence".to_string()))?
            .trim();

        if !remaining_str.is_empty() {
            out.push(remaining_str.to_string());
        }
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
    fn test_split_sequence_escaped_semicolon() {
        let seq = split_sequence(r"new-session -d \; split-window -h").unwrap();
        assert_eq!(seq, vec!["new-session -d", "split-window -h"]);
    }

    #[test]
    fn test_split_sequence_quoted_semicolon() {
        let seq = split_sequence(r#"bind-key x send-keys "echo 1; echo 2""#).unwrap();
        assert_eq!(seq, vec![r#"bind-key x send-keys "echo 1; echo 2""#]);
    }
}
