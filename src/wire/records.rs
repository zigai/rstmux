//! Netstring record encoding, decoding, and tmux format string generators.

use std::io::{BufRead, Cursor};
use std::str::from_utf8;

use crate::error::{Error, Result};

/// Primary record prefix used by rstmux netstrings.
pub const RECORD_PREFIX: &str = "TRST1:";

/// Legacy/compatible record prefix from gotmux.
pub const COMPAT_RECORD_PREFIX: &str = "TGO1:";

const MAX_HEADER_FIELDS: usize = 1024;
const MIN_RECORD_OVERHEAD: usize = 3;

/// Generates a tmux format string that formats requested field names into a length-prefixed netstring record.
#[must_use]
pub fn record_format(fields: &[&str]) -> String {
    let mut out = format!("{RECORD_PREFIX}{}:", fields.len());
    for &f in fields {
        use std::fmt::Write as _;
        let _ = write!(out, "#{{n:{f}}}:#{{{f}}},");
    }
    return out;
}

/// Generates a tmux format string that formats multiple format expressions into a netstring record.
#[must_use]
pub fn expressions_format(exprs: &[&str]) -> String {
    let mut out = format!("{RECORD_PREFIX}{}:", exprs.len());
    for &expr in exprs {
        use std::fmt::Write as _;
        let _ = write!(out, "#{{n:#{{l:}}{expr}}}:{expr},");
    }
    return out;
}

/// Generates a tmux format string that formats a single expression into a netstring record.
#[must_use]
pub fn expression_format(expr: &str) -> String {
    return expressions_format(&[expr]);
}

/// Encodes a list of string values into wire record bytes with terminating LF.
#[must_use]
pub fn encode_record(values: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    let header = format!("{RECORD_PREFIX}{}:", values.len());
    out.extend_from_slice(header.as_bytes());

    for &v in values {
        let field_hdr = format!("{}:", v.len());
        out.extend_from_slice(field_hdr.as_bytes());
        out.extend_from_slice(v.as_bytes());
        out.push(b',');
    }

    out.push(b'\n');
    return out;
}

fn read_decimal<R: BufRead>(r: &mut R, limit: usize) -> Result<(usize, usize)> {
    let mut num_str = String::new();
    let mut bytes_read: usize = 0;

    loop {
        let mut b = [0u8; 1];
        r.read_exact(&mut b)
            .map_err(|_| return Error::Protocol("unexpected EOF in record decimal".to_string()))?;
        bytes_read = bytes_read.saturating_add(1);

        let Some(&c) = b.first() else {
            return Err(Error::Protocol(
                "unexpected EOF in record decimal".to_string(),
            ));
        };

        if c == b':' {
            if num_str.is_empty() {
                return Err(Error::Protocol("empty decimal".to_string()));
            }
            break;
        }

        if !c.is_ascii_digit() {
            return Err(Error::Protocol(
                "invalid character in record decimal length".to_string(),
            ));
        }

        if num_str == "0" {
            return Err(Error::Protocol("leading zero in decimal".to_string()));
        }

        num_str.push(c as char);
        if num_str.len() > 10 {
            return Err(Error::Protocol(
                "record decimal field length overflow".to_string(),
            ));
        }
    }
    let val = num_str
        .parse::<usize>()
        .map_err(|_| return Error::Protocol("failed to parse record decimal length".to_string()))?;

    if val > limit {
        return Err(Error::Protocol(
            "record decimal exceeds maximum limit".to_string(),
        ));
    }

    return Ok((val, bytes_read));
}

fn scan_record_header<R: BufRead>(r: &mut R, max_bytes: usize) -> Result<(usize, usize)> {
    if max_bytes < RECORD_PREFIX.len().saturating_add(MIN_RECORD_OVERHEAD) {
        return Err(Error::Protocol(
            "record max bytes too small for header".to_string(),
        ));
    }

    let mut prefix_5 = [0u8; 5];
    r.read_exact(&mut prefix_5)
        .map_err(|_| return Error::Protocol("failed to read record prefix".to_string()))?;

    let prefix_len: usize = if &prefix_5 == b"TGO1:" {
        5
    } else if &prefix_5 == b"TRST1" {
        let mut colon = [0u8; 1];
        r.read_exact(&mut colon)
            .map_err(|_| return Error::Protocol("failed to read record prefix".to_string()))?;
        if colon.first() != Some(&b':') {
            return Err(Error::Protocol("invalid record prefix".to_string()));
        }
        6
    } else {
        return Err(Error::Protocol(format!(
            "invalid record prefix: {:?}",
            from_utf8(&prefix_5).unwrap_or("<binary>")
        )));
    };

    let (count, dec_bytes) = read_decimal(r, MAX_HEADER_FIELDS)?;
    let used = prefix_len.saturating_add(dec_bytes);
    return Ok((count, used));
}

fn scan_field<R: BufRead>(r: &mut R, max_remaining: usize) -> Result<(Vec<u8>, usize)> {
    let (field_len, dec_bytes) = read_decimal(r, max_remaining)?;
    let mut used = dec_bytes;

    if field_len.saturating_add(1) > max_remaining.saturating_sub(used) {
        return Err(Error::Protocol(
            "field length exceeds remaining budget".to_string(),
        ));
    }

    let mut content = vec![0u8; field_len];
    r.read_exact(&mut content).map_err(|_| {
        return Error::Protocol("unexpected EOF while reading field content".to_string());
    })?;
    used = used.saturating_add(field_len);

    let mut comma = [0u8; 1];
    r.read_exact(&mut comma).map_err(|_| {
        return Error::Protocol("unexpected EOF reading field delimiter".to_string());
    })?;
    used = used.saturating_add(1);

    if comma.first() != Some(&b',') {
        return Err(Error::Protocol(
            "missing comma delimiter after field".to_string(),
        ));
    }

    return Ok((content, used));
}

/// Reads one complete record from a buffered reader and decodes its fields.
pub fn read_record_fields<R: BufRead>(r: &mut R, max_bytes: usize) -> Result<Vec<String>> {
    let (count, mut used) = scan_record_header(r, max_bytes)?;
    let mut fields = Vec::with_capacity(count);

    for _ in 0..count {
        let (content, n) = scan_field(r, max_bytes.saturating_sub(used))?;
        used = used.saturating_add(n);
        let s = String::from_utf8(content).map_err(|_| {
            return Error::Protocol("record field content is not valid utf-8".to_string());
        })?;
        fields.push(s);
    }
    if used >= max_bytes {
        return Err(Error::Protocol("record exceeds byte limit".to_string()));
    }

    let mut term = [0u8; 1];
    r.read_exact(&mut term).map_err(|_| {
        return Error::Protocol("unexpected EOF reading record terminator".to_string());
    })?;
    if term.first() != Some(&b'\n') {
        return Err(Error::Protocol(
            "invalid record terminator, expected LF".to_string(),
        ));
    }

    return Ok(fields);
}

/// Parses all records from the provided raw byte output, verifying expected field count on each row.
pub fn parse_records(data: &[u8], field_count: usize) -> Result<Vec<Vec<String>>> {
    let mut out = Vec::new();
    let mut cursor = Cursor::new(data);

    while (cursor.position() as usize) < data.len() {
        let remaining = data.len().saturating_sub(cursor.position() as usize);
        if remaining == 0 {
            break;
        }

        let fields = read_record_fields(&mut cursor, remaining)?;
        if fields.len() != field_count {
            return Err(Error::Protocol(format!(
                "record field count mismatch: expected {field_count}, got {}",
                fields.len()
            )));
        }

        out.push(fields);
    }

    return Ok(out);
}

/// Decodes octal escape sequences (`\ooo`) in tmux control output into raw bytes.
pub fn decode_octal(data: &[u8], max_bytes: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len().min(max_bytes));
    let mut i = 0;

    while i < data.len() {
        let Some(&b) = data.get(i) else {
            break;
        };

        if b == b'\\' {
            let o1 = data.get(i.saturating_add(1)).copied();
            let o2 = data.get(i.saturating_add(2)).copied();
            let o3 = data.get(i.saturating_add(3)).copied();

            match (o1, o2, o3) {
                (Some(c1), Some(c2), Some(c3))
                    if c1.is_ascii_digit()
                        && c1 <= b'7'
                        && c2.is_ascii_digit()
                        && c2 <= b'7'
                        && c3.is_ascii_digit()
                        && c3 <= b'7' =>
                {
                    let val = (c1 - b'0') as u16 * 64 + (c2 - b'0') as u16 * 8 + (c3 - b'0') as u16;
                    if val > 255 {
                        return Err(Error::Protocol("octal escape overflow".to_string()));
                    }
                    if out.len() >= max_bytes {
                        return Err(Error::OutputLimit);
                    }
                    out.push(val as u8);
                    i = i.saturating_add(4);
                    continue;
                }
                _ => {
                    return Err(Error::Protocol(
                        "malformed octal escape in control output".to_string(),
                    ));
                }
            }
        }

        if out.len() >= max_bytes {
            return Err(Error::OutputLimit);
        }
        out.push(b);
        i = i.saturating_add(1);
    }

    return Ok(out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_record_format() {
        let fmt = record_format(&["session_name", "session_id"]);
        assert_eq!(
            fmt,
            "TRST1:2:#{n:session_name}:#{session_name},#{n:session_id}:#{session_id},"
        );
    }

    #[test]
    fn test_encode_and_parse_record() {
        let data = encode_record(&["my-session", "$0", "editor"]);
        let records = parse_records(&data, 3).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(
            records.first().cloned().unwrap(),
            vec!["my-session", "$0", "editor"]
        );
    }

    #[test]
    fn test_compat_prefix() {
        let compat_data = b"TGO1:2:3:foo,3:bar,\n";
        let records = parse_records(compat_data, 2).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records.first().cloned().unwrap(), vec!["foo", "bar"]);
    }

    #[test]
    fn test_decode_octal() {
        let input = b"hello\\040world\\012";
        let decoded = decode_octal(input, 100).unwrap();
        assert_eq!(decoded, b"hello world\n");
    }
}
