//! Netstring record encoding, decoding, and tmux format string generators.

use crate::error::{Error, Result};
use std::error::Error as StdError;
use std::io::BufRead;
use std::path::PathBuf;
use std::str::{FromStr, from_utf8};

/// Primary record prefix used by rstmux netstrings.
pub(crate) const RECORD_PREFIX: &str = "TRST1:";

const MAX_HEADER_FIELDS: usize = 1024;
const MIN_RECORD_OVERHEAD: usize = 3;

/// Parses a required typed field from a string reference.
pub(crate) fn parse_field<T: FromStr>(value: Option<&str>, name: &str) -> Result<T>
where
    T::Err: StdError + Send + Sync + 'static,
{
    let value = value.ok_or_else(|| return Error::Protocol(format!("missing {name}")))?;
    return value.parse().map_err(|source| {
        return Error::protocol_source(format!("invalid {name}: {value:?}"), source);
    });
}

/// An empty optional field represents absence; malformed nonempty values are errors.
pub(crate) fn parse_optional_field<T: FromStr>(value: Option<&str>, name: &str) -> Result<Option<T>>
where
    T::Err: StdError + Send + Sync + 'static,
{
    if value.is_some_and(str::is_empty) {
        return Ok(None);
    }
    return parse_field(value, name).map(Some);
}

/// Parses a path field from a string reference.
pub(crate) fn parse_path_field(value: Option<&str>, name: &str) -> Result<PathBuf> {
    let s = value.ok_or_else(|| return Error::Protocol(format!("missing {name}")))?;
    return Ok(PathBuf::from(s));
}

/// Generates a tmux format string that formats requested field names into a length-prefixed netstring record.
#[must_use]
pub(crate) fn record_format(fields: &[&str]) -> String {
    let mut out = format!("{RECORD_PREFIX}{}:", fields.len());
    for &f in fields {
        out.push_str("#{n:");
        out.push_str(f);
        out.push_str("}:#{");
        out.push_str(f);
        out.push_str("},");
    }
    return out;
}

/// Generates a tmux format string that formats multiple format expressions into a netstring record.
#[must_use]
pub(crate) fn expressions_format(exprs: &[&str]) -> String {
    let mut out = format!("{RECORD_PREFIX}{}:", exprs.len());
    for &expr in exprs {
        let nested = nested_expression(expr);

        out.push_str("#{n:#{l:}");
        out.push_str(&nested);
        out.push_str("}:");
        out.push_str(&nested);
        out.push(',');
    }
    return out;
}

// Escapes stray `}` and drops a trailing `#` or unclosed `#{` so the expression cannot
// close or corrupt the enclosing `#{n:...}` wrapper.
fn nested_expression(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let mut openings = Vec::new();
    let mut chars = expr.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '#' {
            let Some(&next) = chars.peek() else {
                break;
            };
            if next == '{' {
                openings.push(out.len());
            }

            if matches!(next, ',' | '#' | '{' | '}' | ':') {
                out.push(c);
                out.push(next);
                chars.next();
                continue;
            }
        }

        if c == '}' && openings.pop().is_none() {
            out.push_str("#}");
            continue;
        }

        out.push(c);
    }

    if let Some(&first) = openings.first() {
        out.truncate(first);
    }
    return out;
}

fn read_decimal<R: BufRead>(r: &mut R, limit: usize) -> Result<(usize, usize)> {
    let mut num_str = String::new();
    let mut bytes_read: usize = 0;

    loop {
        let mut b = [0u8; 1];
        r.read_exact(&mut b).map_err(|source| {
            return Error::protocol_source("unexpected EOF in record decimal", source);
        })?;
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

    let val = num_str.parse::<usize>().map_err(|source| {
        return Error::protocol_source("failed to parse record decimal length", source);
    })?;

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

    let mut prefix = [0u8; RECORD_PREFIX.len()];
    r.read_exact(&mut prefix)
        .map_err(|source| return Error::protocol_source("failed to read record prefix", source))?;
    if prefix != *RECORD_PREFIX.as_bytes() {
        return Err(Error::Protocol(format!(
            "invalid record prefix: {:?}",
            from_utf8(&prefix).unwrap_or("<binary>")
        )));
    }
    let prefix_len = prefix.len();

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
    r.read_exact(&mut content).map_err(|source| {
        return Error::protocol_source("unexpected EOF while reading field content", source);
    })?;
    used = used.saturating_add(field_len);

    let mut comma = [0u8; 1];
    r.read_exact(&mut comma).map_err(|source| {
        return Error::protocol_source("unexpected EOF reading field delimiter", source);
    })?;
    used = used.saturating_add(1);

    if comma.first() != Some(&b',') {
        return Err(Error::Protocol(
            "missing comma delimiter after field".to_string(),
        ));
    }

    return Ok((content, used));
}

/// Reads one complete record from a buffered reader and decodes its fields as raw bytes.
pub(crate) fn read_record_bytes_fields<R: BufRead>(
    r: &mut R,
    max_bytes: usize,
) -> Result<Vec<Vec<u8>>> {
    let (count, mut used) = scan_record_header(r, max_bytes)?;
    let mut fields = Vec::with_capacity(count);

    for _ in 0..count {
        let (content, n) = scan_field(r, max_bytes.saturating_sub(used))?;
        used = used.saturating_add(n);
        fields.push(content);
    }
    if used >= max_bytes {
        return Err(Error::Protocol("record exceeds byte limit".to_string()));
    }

    let mut term = [0u8; 1];
    r.read_exact(&mut term).map_err(|source| {
        return Error::protocol_source("unexpected EOF reading record terminator", source);
    })?;
    if term.first() != Some(&b'\n') {
        return Err(Error::Protocol(
            "invalid record terminator, expected LF".to_string(),
        ));
    }

    return Ok(fields);
}

/// Parses all records from the provided raw byte output as raw bytes, verifying expected field count on each row.
pub(crate) fn parse_records_bytes(data: &[u8], field_count: usize) -> Result<Vec<Vec<Vec<u8>>>> {
    let mut out = Vec::new();
    let mut rem = data;

    while !rem.is_empty() {
        let len = rem.len();
        let fields = read_record_bytes_fields(&mut rem, len)?;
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

/// Parses all records from the provided raw byte output, verifying expected field count on each row.
pub(crate) fn parse_records(data: &[u8], field_count: usize) -> Result<Vec<Vec<String>>> {
    let rows = parse_records_bytes(data, field_count)?;
    return Ok(rows
        .into_iter()
        .map(|row| {
            return row
                .into_iter()
                .map(|b| return String::from_utf8_lossy(&b).into_owned())
                .collect();
        })
        .collect());
}

/// Decodes octal escape sequences (`\ooo`) in tmux control output into raw bytes.
pub(crate) fn decode_octal(data: &[u8], max_bytes: usize) -> Result<Vec<u8>> {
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
                    if c1 > b'3' {
                        return Err(Error::Protocol("octal escape overflow".to_string()));
                    }
                    let val = (c1 - b'0') * 64 + (c2 - b'0') * 8 + (c3 - b'0');

                    if out.len() >= max_bytes {
                        return Err(Error::OutputLimit);
                    }
                    out.push(val);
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

    fn parse_bytes_field<T: FromStr>(value: Option<&[u8]>, name: &str) -> Result<T>
    where
        T::Err: StdError + Send + Sync + 'static,
    {
        let bytes = value.ok_or_else(|| return Error::Protocol(format!("missing {name}")))?;
        let text = from_utf8(bytes).map_err(|source| {
            return Error::protocol_source(format!("invalid utf-8 in {name}"), source);
        })?;
        return text.parse().map_err(|source| {
            return Error::protocol_source(format!("invalid {name}: {text:?}"), source);
        });
    }

    fn parse_path_bytes_field(value: Option<&[u8]>, name: &str) -> Result<PathBuf> {
        let bytes = value.ok_or_else(|| return Error::Protocol(format!("missing {name}")))?;
        #[cfg(unix)]
        {
            use std::ffi::OsString;
            use std::os::unix::ffi::OsStringExt;
            return Ok(PathBuf::from(OsString::from_vec(bytes.to_vec())));
        }
        #[cfg(not(unix))]
        {
            return Ok(PathBuf::from(String::from_utf8_lossy(bytes).into_owned()));
        }
    }

    fn parse_optional_path_field(value: Option<&str>, name: &str) -> Result<Option<PathBuf>> {
        if value.is_some_and(str::is_empty) {
            return Ok(None);
        }
        return parse_path_field(value, name).map(Some);
    }

    fn parse_lossy_string_field<S: AsRef<[u8]> + ?Sized>(value: Option<&S>) -> String {
        return value.map_or_else(String::new, |b| {
            return String::from_utf8_lossy(b.as_ref()).into_owned();
        });
    }

    fn parse_optional_lossy_string_field<S: AsRef<[u8]> + ?Sized>(
        value: Option<&S>,
    ) -> Option<String> {
        let s = parse_lossy_string_field(value);
        if s.is_empty() {
            return None;
        }
        return Some(s);
    }

    fn expression_format(expr: &str) -> String {
        return expressions_format(&[expr]);
    }

    fn encode_record(values: &[&str]) -> Vec<u8> {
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

    use std::io::Cursor;

    #[test]
    fn test_record_round_trip() {
        let large_string = "x".repeat(1000);
        let values = [
            "",
            "a\tb\r\nc",
            "\\\"'$;#{pane_id}",
            "\0\u{00ff}\u{0100}",
            "%end 1 9 1\n%begin 1 10 1\n",
            &large_string,
        ];

        let wire = encode_record(&values);
        let mut cursor = Cursor::new(&wire);
        let decoded = read_record_bytes_fields(&mut cursor, wire.len()).unwrap();
        assert_eq!(
            decoded,
            values
                .iter()
                .map(|s| return s.as_bytes().to_vec())
                .collect::<Vec<_>>()
        );

        let rows = parse_records(&wire, values.len()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0], values);
    }

    #[test]
    fn test_record_prefix_and_wire_format() {
        let wire = encode_record(&["hello", "world"]);
        let wire_str = String::from_utf8(wire).unwrap();

        assert!(wire_str.starts_with(RECORD_PREFIX));
        assert!(wire_str.ends_with('\n'));
        assert_eq!(wire_str, "TRST1:2:5:hello,5:world,\n");
    }

    #[test]
    fn test_foreign_record_prefix_is_rejected() {
        assert!(parse_records(b"TGO1:2:3:foo,3:bar,\n", 2).is_err());
    }

    #[test]
    fn test_record_format_string_generators() {
        let fmt = record_format(&["session_name", "window_name"]);
        assert_eq!(
            fmt,
            "TRST1:2:#{n:session_name}:#{session_name},#{n:window_name}:#{window_name},"
        );

        let single_expr = expression_format("#{pane_id}");
        assert_eq!(single_expr, "TRST1:1:#{n:#{l:}#{pane_id}}:#{pane_id},");

        let empty_exprs = expressions_format(&[]);
        assert_eq!(empty_exprs, "TRST1:0:");

        let multi_exprs = expressions_format(&["#{session_name}", "#{window_name}"]);
        assert_eq!(
            multi_exprs,
            "TRST1:2:#{n:#{l:}#{session_name}}:#{session_name},#{n:#{l:}#{window_name}}:#{window_name},"
        );
    }

    #[test]
    fn test_parse_records_multiple_rows() {
        let mut wire = Vec::new();
        wire.extend(encode_record(&["row0_col0", "row0_col1"]));
        wire.extend(encode_record(&["row1_col0", "row1_col1"]));
        wire.extend(encode_record(&["row2_col0", "row2_col1"]));

        let rows = parse_records(&wire, 2).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], vec!["row0_col0", "row0_col1"]);
        assert_eq!(rows[1], vec!["row1_col0", "row1_col1"]);
        assert_eq!(rows[2], vec!["row2_col0", "row2_col1"]);
    }

    #[test]
    fn test_parse_records_empty_input() {
        let rows = parse_records(&[], 2).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn test_parse_records_field_count_mismatch() {
        let wire = encode_record(&["only_one"]);
        assert!(parse_records(&wire, 2).is_err());
        assert!(parse_records(&wire, 0).is_err());
    }

    #[test]
    fn test_malformed_records_header_syntax() {
        let malformed_cases = [
            "TRST1:0:\r\n",
            "TUNKNOWN:0:\n",
            "TRST1:01:0:,\n",
            "TRST1:1:00:,\n",
            "TRST1:-1:\n",
            "TRST1:1:0:;\n",
        ];

        for case in &malformed_cases {
            let bytes = case.as_bytes();
            let mut cursor = Cursor::new(bytes);
            assert!(read_record_bytes_fields(&mut cursor, bytes.len()).is_err());
        }
    }

    #[test]
    fn test_malicious_record_length_bounds() {
        let overflow_len = b"TRST1:1:9999999999999999999999999999999999999999999999999:\n";
        let mut cursor = Cursor::new(overflow_len);
        assert!(read_record_bytes_fields(&mut cursor, 1024).is_err());

        let u64_overflow = b"TRST1:18446744073709551616:0:,\n";
        let mut cursor2 = Cursor::new(u64_overflow);
        assert!(read_record_bytes_fields(&mut cursor2, 1024).is_err());
    }

    #[test]
    fn test_malicious_header_field_count_limit() {
        let huge_fields = b"TRST1:1025:\n";
        let mut cursor = Cursor::new(huge_fields);
        assert!(read_record_bytes_fields(&mut cursor, 1024).is_err());
    }

    #[test]
    fn test_truncated_record_buffers() {
        let truncated_cases: &[&[u8]] = &[
            b"",
            b"TRST1:",
            b"TRST1:1:",
            b"TRST1:1:5",
            b"TRST1:1:5:ab,\n",
            b"TRST1:1:2:ab",
            b"TRST1:1:1:a,",
        ];

        for case in truncated_cases {
            let mut cursor = Cursor::new(case);
            assert!(read_record_bytes_fields(&mut cursor, 1024).is_err());
        }
    }

    #[test]
    fn test_corrupt_record_delimiters() {
        let corrupt_cases: &[&[u8]] = &[
            b"TRST1:1:0:;\n",
            b"TRST1:1:2:ab;\n",
            b"TRST1:1#2:ab,\n",
            b"TRST1:1:2:ab,\r",
        ];

        for case in corrupt_cases {
            let mut cursor = Cursor::new(case);
            assert!(read_record_bytes_fields(&mut cursor, 1024).is_err());
        }
    }

    #[test]
    fn test_record_reader_byte_limit() {
        let wire = encode_record(&["field1", "field2"]);
        let full_len = wire.len();

        let mut cursor_ok = Cursor::new(&wire);
        assert!(read_record_bytes_fields(&mut cursor_ok, full_len).is_ok());

        let mut cursor_err = Cursor::new(&wire);
        assert!(read_record_bytes_fields(&mut cursor_err, full_len.saturating_sub(1)).is_err());
    }

    #[test]
    fn test_decode_octal_valid_sequences() {
        let input = b"a\\000\\012\\015\\134\\377";
        let decoded = decode_octal(input, 10).unwrap();
        assert_eq!(decoded, vec![b'a', 0, b'\n', b'\r', b'\\', 255]);

        let plain = b"hello world";
        let decoded_plain = decode_octal(plain, 20).unwrap();
        assert_eq!(decoded_plain, plain);
    }

    #[test]
    fn test_decode_octal_invalid_escapes() {
        let invalid_cases: &[&[u8]] = &[b"\\", b"\\12", b"\\12x", b"\\400", b"\\999"];
        for case in invalid_cases {
            assert!(decode_octal(case, 100).is_err());
        }
    }

    #[test]
    fn test_decode_octal_byte_limit() {
        assert!(decode_octal(b"abc", 2).is_err());
        assert_eq!(decode_octal(b"abc", 3).unwrap(), b"abc");
    }

    #[test]
    fn test_utf8_multibyte_records() {
        let emoji = "🦀";
        let cjk = "日本語";
        let accent = "café";

        let wire = encode_record(&[emoji, cjk, accent]);
        let wire_str = String::from_utf8(wire.clone()).unwrap();

        assert!(wire_str.contains("4:🦀,"));
        assert!(wire_str.contains("9:日本語,"));
        assert!(wire_str.contains("5:café,"));

        let rows = parse_records(&wire, 3).unwrap();
        assert_eq!(rows[0], vec![emoji, cjk, accent]);
    }

    #[test]
    fn test_non_utf8_record_parsing() {
        let mut wire = Vec::new();
        wire.extend_from_slice(b"TRST1:3:3:foo,4:\xe9\xf1ab,2:42,\n");

        let byte_rows = parse_records_bytes(&wire, 3).unwrap();
        assert_eq!(byte_rows.len(), 1);
        assert_eq!(byte_rows[0][0], b"foo");
        assert_eq!(byte_rows[0][1], b"\xe9\xf1ab");
        assert_eq!(byte_rows[0][2], b"42");

        let string_rows = parse_records(&wire, 3).unwrap();
        assert_eq!(string_rows[0][0], "foo");
        assert!(string_rows[0][1].contains('\u{FFFD}'));
        assert_eq!(string_rows[0][2], "42");

        let path = parse_path_bytes_field(Some(&byte_rows[0][1]), "test_path").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            assert_eq!(path.as_os_str().as_bytes(), b"\xe9\xf1ab");
        }

        let num: usize = parse_bytes_field(Some(&byte_rows[0][2]), "test_num").unwrap();
        assert_eq!(num, 42);

        assert!(parse_bytes_field::<usize>(Some(&byte_rows[0][1]), "invalid_utf8").is_err());

        let opt_path = parse_optional_path_field(Some("abc"), "opt_path").unwrap();
        assert_eq!(opt_path, Some(PathBuf::from("abc")));

        let lossy = parse_lossy_string_field(Some(&b"\xe9"[..]));
        assert_eq!(lossy, "\u{FFFD}");

        let opt_lossy = parse_optional_lossy_string_field(Some(&b""[..]));
        assert_eq!(opt_lossy, None);
    }
}
