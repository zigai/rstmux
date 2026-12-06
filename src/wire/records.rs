//! Byte-preserving record encoding, decoding, and tmux format string generators.

use crate::error::{Error, Result};
use std::error::Error as StdError;
use std::io::BufRead;
#[cfg(test)]
use std::path::PathBuf;
use std::str::FromStr;
#[cfg(test)]
use std::str::from_utf8;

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

#[cfg(test)]
/// Parses a path field from a string reference.
pub(crate) fn parse_path_field(value: Option<&str>, name: &str) -> Result<PathBuf> {
    let s = value.ok_or_else(|| return Error::Protocol(format!("missing {name}")))?;
    return Ok(PathBuf::from(s));
}

/// Generates a record with one quoted tmux expansion per named field.
#[must_use]
pub(crate) fn record_format(fields: &[&str]) -> String {
    let mut out = format!("{RECORD_PREFIX}{}:", fields.len());
    for &f in fields {
        out.push_str("=#{q");
        out.push(if f.contains(':') { ';' } else { ':' });
        out.push_str(f);
        out.push_str("}|");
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

/// The consumed prefix includes the offending byte on malformed input and the LF
/// on success. A byte-limit failure consumes no bytes beyond that limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordScan {
    Complete(usize),
    NeedMore,
    Invalid(usize),
}

#[derive(Clone, Copy)]
enum ScanPhase {
    Prefix,
    Decimal {
        value: usize,
        digits: usize,
        zero: bool,
        header: bool,
    },
    Field,
    Content(usize),
    Comma,
    Quoted,
    Escaped,
    Terminator,
}

// Kept between reader buffers so a large or fragmented record is scanned in
// linear time. The slice scanner and streaming reader use the same transitions.
struct Scanner {
    phase: ScanPhase,
    used: usize,
    left: usize,
    max_bytes: usize,
}

impl Scanner {
    fn new(max_bytes: usize) -> Self {
        return Self {
            phase: ScanPhase::Prefix,
            used: 0,
            left: 0,
            max_bytes,
        };
    }

    fn next_field(&mut self) {
        self.left -= 1;
        self.phase = if self.left == 0 {
            ScanPhase::Terminator
        } else {
            ScanPhase::Field
        };
    }

    fn push(&mut self, byte: u8) -> RecordScan {
        if self.max_bytes < RECORD_PREFIX.len() + MIN_RECORD_OVERHEAD || self.used >= self.max_bytes
        {
            return RecordScan::Invalid(self.used);
        }
        let index = self.used;
        self.used += 1;

        match self.phase {
            ScanPhase::Prefix => {
                if RECORD_PREFIX.as_bytes().get(index) != Some(&byte) {
                    return RecordScan::Invalid(self.used);
                }
                if self.used == RECORD_PREFIX.len() {
                    self.phase = ScanPhase::Decimal {
                        value: 0,
                        digits: 0,
                        zero: false,
                        header: true,
                    };
                }
            }
            ScanPhase::Field if byte == b'=' => self.phase = ScanPhase::Quoted,
            ScanPhase::Field => {
                self.phase = ScanPhase::Decimal {
                    value: 0,
                    digits: 0,
                    zero: false,
                    header: false,
                };
                return self.decimal(byte, 0, 0, false, false);
            }
            ScanPhase::Decimal {
                value,
                digits,
                zero,
                header,
            } => {
                return self.decimal(byte, value, digits, zero, header);
            }
            ScanPhase::Content(remaining) => {
                self.phase = if remaining == 1 {
                    ScanPhase::Comma
                } else {
                    ScanPhase::Content(remaining - 1)
                };
            }
            ScanPhase::Comma => {
                if byte != b',' {
                    return RecordScan::Invalid(self.used);
                }
                self.next_field();
            }
            ScanPhase::Quoted => match byte {
                b'|' => self.next_field(),
                b'\\' => self.phase = ScanPhase::Escaped,
                _ => {}
            },
            ScanPhase::Escaped => self.phase = ScanPhase::Quoted,
            ScanPhase::Terminator => {
                return if byte == b'\n' {
                    RecordScan::Complete(self.used)
                } else {
                    RecordScan::Invalid(self.used)
                };
            }
        }
        return self.pending();
    }

    fn pending(&self) -> RecordScan {
        return if self.used >= self.max_bytes {
            RecordScan::Invalid(self.used)
        } else {
            RecordScan::NeedMore
        };
    }

    fn decimal(
        &mut self,
        byte: u8,
        value: usize,
        digits: usize,
        zero: bool,
        header: bool,
    ) -> RecordScan {
        if byte == b':' {
            if digits == 0 {
                return RecordScan::Invalid(self.used);
            }
            let remaining = self.max_bytes - self.used;

            if header {
                // Every field needs at least "=|" and the record needs LF.
                if value.saturating_mul(2).saturating_add(1) > remaining {
                    return RecordScan::Invalid(self.used);
                }
                self.left = value;
                self.phase = if value == 0 {
                    ScanPhase::Terminator
                } else {
                    ScanPhase::Field
                };
            } else {
                // Payload, comma, then at least a final LF must all fit.
                if value > remaining.saturating_sub(2) || remaining < 2 {
                    return RecordScan::Invalid(self.used);
                }
                self.phase = if value == 0 {
                    ScanPhase::Comma
                } else {
                    ScanPhase::Content(value)
                };
            }
            return self.pending();
        }
        if !byte.is_ascii_digit() || (zero && digits != 0) {
            return RecordScan::Invalid(self.used);
        }
        let limit = if header {
            MAX_HEADER_FIELDS
        } else {
            self.max_bytes
        };
        let Some(value) = value
            .checked_mul(10)
            .and_then(|v| return v.checked_add(usize::from(byte - b'0')))
        else {
            return RecordScan::Invalid(self.used);
        };
        if value > limit {
            return RecordScan::Invalid(self.used);
        }
        self.phase = ScanPhase::Decimal {
            value,
            digits: digits + 1,
            zero: byte == b'0' && digits == 0,
            header,
        };
        return self.pending();
    }
}

/// Validates one complete record without allocating or decoding field values.
pub(crate) fn scan_record(data: &[u8], max_bytes: usize) -> RecordScan {
    if max_bytes < RECORD_PREFIX.len() + MIN_RECORD_OVERHEAD {
        return RecordScan::Invalid(0);
    }
    let mut scanner = Scanner::new(max_bytes);
    for &byte in data {
        let result = scanner.push(byte);
        if result != RecordScan::NeedMore {
            return result;
        }
    }
    return RecordScan::NeedMore;
}

fn record_error(message: &str) -> Error {
    return Error::Record(message.to_owned());
}

// The scanner validates the structure and arithmetic before this decoding pass.
fn decoded_decimal(data: &mut &[u8]) -> Result<usize> {
    let end = data
        .iter()
        .position(|byte| return *byte == b':')
        .ok_or_else(|| return record_error("truncated record"))?;
    let (digits, rest) = data
        .split_at_checked(end)
        .ok_or_else(|| return record_error("truncated record"))?;
    *data = rest
        .strip_prefix(b":")
        .ok_or_else(|| return record_error("truncated record"))?;

    let mut value = 0usize;
    for &byte in digits {
        value = value
            .checked_mul(10)
            .and_then(|value| return value.checked_add(usize::from(byte - b'0')))
            .ok_or_else(|| return record_error("malformed record or byte limit exceeded"))?;
    }

    return Ok(value);
}

fn decode_validated_fields(mut data: &[u8], mut field: impl FnMut(&[u8])) -> Result<()> {
    data = data
        .strip_prefix(RECORD_PREFIX.as_bytes())
        .ok_or_else(|| return record_error("malformed record or byte limit exceeded"))?;
    let count = decoded_decimal(&mut data)?;

    let mut scratch = Vec::new();
    for _ in 0..count {
        if let Some(quoted) = data.strip_prefix(b"=") {
            data = quoted;
            let mut escaped = false;
            let mut end = None;

            scratch.clear();
            let mut iter = data.iter().copied().enumerate();
            while let Some((index, byte)) = iter.next() {
                if byte == b'|' {
                    end = Some(index);
                    break;
                }
                if byte == b'\\' {
                    if !escaped {
                        scratch.extend_from_slice(
                            data.get(..index)
                                .ok_or_else(|| return record_error("truncated record"))?,
                        );
                        escaped = true;
                    }

                    let (_, next) = iter
                        .next()
                        .ok_or_else(|| return record_error("truncated record"))?;
                    scratch.push(next);
                } else if escaped {
                    scratch.push(byte);
                }
            }

            let end = end.ok_or_else(|| return record_error("truncated record"))?;
            let (value, rest) = data
                .split_at_checked(end)
                .ok_or_else(|| return record_error("truncated record"))?;
            field(if escaped { &scratch } else { value });
            data = rest
                .strip_prefix(b"|")
                .ok_or_else(|| return record_error("truncated record"))?;
        } else {
            let len = decoded_decimal(&mut data)?;
            let (value, rest) = data
                .split_at_checked(len)
                .ok_or_else(|| return record_error("truncated record"))?;
            field(value);
            data = rest
                .strip_prefix(b",")
                .ok_or_else(|| return record_error("truncated record"))?;
        }
    }
    return Ok(());
}

/// Decodes a slice directly, borrowing unescaped values for each callback and
/// reusing one scratch buffer for escaped fields. Returns bytes consumed.
pub(crate) fn decode_record_slice(
    data: &[u8],
    max_bytes: usize,
    field: impl FnMut(&[u8]),
) -> Result<usize> {
    match scan_record(data, max_bytes) {
        RecordScan::Complete(used) => {
            let record = data
                .get(..used)
                .ok_or_else(|| return record_error("truncated record"))?;
            decode_validated_fields(record, field)?;
            return Ok(used);
        }
        RecordScan::NeedMore => return Err(record_error("truncated record")),
        RecordScan::Invalid(_) => {
            return Err(record_error("malformed record or byte limit exceeded"));
        }
    }
}

/// Reads exactly one bounded record, leaving any subsequent bytes in the reader.
pub(crate) fn read_record_bytes_fields<R: BufRead>(
    r: &mut R,
    max_bytes: usize,
) -> Result<Vec<Vec<u8>>> {
    if max_bytes < RECORD_PREFIX.len() + MIN_RECORD_OVERHEAD {
        return Err(record_error("record byte limit too small"));
    }
    let mut scanner = Scanner::new(max_bytes);
    let mut wire = Vec::new();
    loop {
        let buffer = r.fill_buf().map_err(Error::Io)?;
        if buffer.is_empty() {
            return Err(record_error("truncated record"));
        }
        let mut consumed = 0;
        let mut result = RecordScan::NeedMore;

        for &byte in buffer {
            result = scanner.push(byte);
            consumed += 1;

            if result != RecordScan::NeedMore {
                break;
            }
        }

        wire.extend_from_slice(
            buffer
                .get(..consumed)
                .ok_or_else(|| return record_error("truncated record"))?,
        );
        r.consume(consumed);

        match result {
            RecordScan::NeedMore => {}
            RecordScan::Invalid(_) => {
                return Err(record_error("malformed record or byte limit exceeded"));
            }
            RecordScan::Complete(_) => {
                let mut fields = Vec::new();
                decode_validated_fields(&wire, |bytes| fields.push(bytes.to_vec()))?;
                return Ok(fields);
            }
        }
    }
}

/// Parses raw records, verifying the requested field count on every row.
pub(crate) fn parse_records_bytes(data: &[u8], field_count: usize) -> Result<Vec<Vec<Vec<u8>>>> {
    let mut rows = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let mut fields = Vec::new();
        let consumed = decode_record_slice(rest, rest.len(), |bytes| fields.push(bytes.to_vec()))?;
        if fields.len() != field_count {
            return Err(record_error("record field count mismatch"));
        }
        rows.push(fields);
        rest = rest
            .get(consumed..)
            .ok_or_else(|| return record_error("truncated record"))?;
    }

    return Ok(rows);
}

/// Parses all records from the provided raw byte output, verifying expected field count on each row.
pub(crate) fn parse_records(data: &[u8], field_count: usize) -> Result<Vec<Vec<String>>> {
    let rows = parse_records_bytes(data, field_count)?;
    return rows
        .into_iter()
        .map(|row| {
            return row
                .into_iter()
                .map(|bytes| return String::from_utf8(bytes).map_err(Error::RecordEncoding))
                .collect();
        })
        .collect();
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

    use std::io::{BufReader, Cursor};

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
        assert_eq!(fmt, "TRST1:2:=#{q:session_name}|=#{q:window_name}|");
        assert_eq!(
            record_format(&["t:session_created", "session_name"]),
            "TRST1:2:=#{q;t:session_created}|=#{q:session_name}|"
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
    fn quoted_and_legacy_records_preserve_binary_and_framing_text() {
        let wire = b"TRST1:3:=a\\|b\\\\c\n%end 1 2 3|\x34:\xff\nxy,=last\\ value|\n";
        assert_eq!(
            parse_records_bytes(wire, 3).unwrap(),
            vec![vec![
                b"a|b\\c\n%end 1 2 3".to_vec(),
                b"\xff\nxy".to_vec(),
                b"last value".to_vec()
            ]]
        );
        assert!(matches!(
            parse_records(wire, 3),
            Err(Error::RecordEncoding(_))
        ));
    }

    #[test]
    fn scanner_handles_every_split_of_quoted_and_length_records() {
        let records: &[&[u8]] = &[
            b"TRST1:2:=a\\|b\\\\c\n%end 1 2 3|=tail|\n",
            b"TRST1:2:15:line\n%end 1 2 3,3:xyz,\n",
        ];
        for &record in records {
            for split in 0..record.len() {
                assert_eq!(
                    scan_record(&record[..split], record.len()),
                    RecordScan::NeedMore,
                    "split {split}"
                );
            }
            assert_eq!(
                scan_record(record, record.len()),
                RecordScan::Complete(record.len())
            );
            let mut reader = BufReader::with_capacity(1, Cursor::new(record));
            assert_eq!(
                read_record_bytes_fields(&mut reader, record.len())
                    .unwrap()
                    .len(),
                2
            );
            assert!(matches!(
                scan_record(record, record.len() - 1),
                RecordScan::Invalid(_)
            ));
        }
    }

    #[test]
    fn scanner_reports_exact_invalid_prefix_and_truncation() {
        let cases: &[(&[u8], usize)] = &[
            (b"XRST1:0:\n", 1),
            (b"TRST1::\n", 7),
            (b"TRST1:01:\n", 8),
            (b"TRST1:1025:\n", 10),
            (b"TRST1:1:00:,\n", 10),
            (b"TRST1:1:1:a;\n", 12),
            (b"TRST1:0:\r\n", 9),
        ];
        for &(wire, consumed) in cases {
            assert_eq!(scan_record(wire, 1024), RecordScan::Invalid(consumed));
            assert!(matches!(
                parse_records_bytes(wire, 1),
                Err(Error::Record(_))
            ));
        }

        for wire in [b"TRST1:1:=abc\\".as_slice(), b"TRST1:1:4:ab".as_slice()] {
            assert_eq!(scan_record(wire, 1024), RecordScan::NeedMore);
            assert!(matches!(
                read_record_bytes_fields(&mut Cursor::new(wire), 1024),
                Err(Error::Record(_))
            ));
        }
    }

    #[test]
    fn scanner_enforces_field_count_and_encoded_byte_limits() {
        let mut wire = b"TRST1:1024:".to_vec();
        for _ in 0..1024 {
            wire.extend_from_slice(b"=|");
        }
        wire.push(b'\n');
        assert_eq!(
            scan_record(&wire, wire.len()),
            RecordScan::Complete(wire.len())
        );
        assert_eq!(parse_records_bytes(&wire, 1024).unwrap()[0].len(), 1024);
        assert!(matches!(
            scan_record(&wire, wire.len() - 1),
            RecordScan::Invalid(_)
        ));
        assert!(matches!(
            scan_record(b"TRST1:1025:", 4096),
            RecordScan::Invalid(10)
        ));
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

        assert!(matches!(
            parse_records(&wire, 3),
            Err(Error::RecordEncoding(_))
        ));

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
