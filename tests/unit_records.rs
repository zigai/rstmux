//! Unit tests covering netstring record encoding and decoding, header framing,
//! buffer boundaries, octal escape decoding, and canonical identifier validation.

use std::collections::HashMap;
use std::io::Cursor;

use rstmux::handles::{ClientName, PaneID, SessionID, WindowID};
use rstmux::layout::Layout;
use rstmux::records::{
    ClientInfo, PaneInfo, SelectionInfo, SessionInfo, WindowInfo, WindowLinkInfo,
};
use rstmux::wire::{
    RECORD_PREFIX, decode_octal, encode_record, expression_format, expressions_format,
    parse_records, read_record_fields, record_format,
};

/// Tests encoding and decoding arbitrary values including control characters, format escapes, and long strings.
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
    let decoded = read_record_fields(&mut cursor, wire.len()).unwrap();
    assert_eq!(decoded, values);

    let rows = parse_records(&wire, values.len()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0], values);
}

/// Tests that encoded records start with the TRST1: prefix, include correct lengths, and end with newline.
#[test]
fn test_record_prefix_and_wire_format() {
    let wire = encode_record(&["hello", "world"]);
    let wire_str = String::from_utf8(wire).unwrap();

    assert!(wire_str.starts_with(RECORD_PREFIX));
    assert!(wire_str.ends_with('\n'));
    assert_eq!(wire_str, "TRST1:2:5:hello,5:world,\n");
}

/// Tests that legacy TGO1: record headers from gotmux are accepted for compatibility.
#[test]
fn test_compat_record_prefix_support() {
    let legacy = b"TGO1:2:3:foo,3:bar,\n";
    let rows = parse_records(legacy, 2).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0], vec!["foo", "bar"]);

    let mut cursor = Cursor::new(legacy);
    let fields = read_record_fields(&mut cursor, legacy.len()).unwrap();
    assert_eq!(fields, vec!["foo", "bar"]);

    // Mixed records: one TRST1: and one TGO1: concatenated
    let mut mixed = encode_record(&["one", "two"]);
    mixed.extend_from_slice(b"TGO1:2:5:three,4:four,\n");
    let mixed_rows = parse_records(&mixed, 2).unwrap();
    assert_eq!(mixed_rows.len(), 2);
    assert_eq!(mixed_rows[0], vec!["one", "two"]);
    assert_eq!(mixed_rows[1], vec!["three", "four"]);
}

/// Tests tmux format string generators for netstring records.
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

/// Tests parsing multiple concatenated netstring records in a single buffer.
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

/// Tests that empty data slices return an empty vector of rows without error.
#[test]
fn test_parse_records_empty_input() {
    let rows = parse_records(&[], 2).unwrap();
    assert!(rows.is_empty());
}

/// Tests that a mismatch between expected field count and record field count returns an error.
#[test]
fn test_parse_records_field_count_mismatch() {
    let wire = encode_record(&["only_one"]);
    assert!(parse_records(&wire, 2).is_err());
    assert!(parse_records(&wire, 0).is_err());
}

/// Tests rejection of malformed record headers (leading zeros, carriage return, unknown prefix).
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
        assert!(
            read_record_fields(&mut cursor, bytes.len()).is_err(),
            "expected error for malformed header {case:?}"
        );
    }
}

/// Tests that absurdly large or overflowing field lengths are safely rejected.
#[test]
fn test_malicious_record_length_bounds() {
    let overflow_len = b"TRST1:1:9999999999999999999999999999999999999999999999999:\n";
    let mut cursor = Cursor::new(overflow_len);
    assert!(read_record_fields(&mut cursor, 1024).is_err());

    let u64_overflow = b"TRST1:18446744073709551616:0:,\n";
    let mut cursor2 = Cursor::new(u64_overflow);
    assert!(read_record_fields(&mut cursor2, 1024).is_err());
}

/// Tests that header field counts exceeding the maximum bound (1024) are rejected.
#[test]
fn test_malicious_header_field_count_limit() {
    let huge_fields = b"TRST1:1025:\n";
    let mut cursor = Cursor::new(huge_fields);
    assert!(read_record_fields(&mut cursor, 1024).is_err());
}

/// Tests rejection of buffers truncated during header, field length, or field body.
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
        assert!(
            read_record_fields(&mut cursor, 1024).is_err(),
            "expected error for truncated buffer {case:?}"
        );
    }
}

/// Tests rejection of corrupt field and record delimiters.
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
        assert!(
            read_record_fields(&mut cursor, 1024).is_err(),
            "expected error for corrupt delimiter {case:?}"
        );
    }
}

/// Tests enforcement of the maximum byte limit on record reader streams.
#[test]
fn test_record_reader_byte_limit() {
    let wire = encode_record(&["field1", "field2"]);
    let full_len = wire.len();

    // Reader with exact byte limit succeeds
    let mut cursor_ok = Cursor::new(&wire);
    assert!(read_record_fields(&mut cursor_ok, full_len).is_ok());

    // Reader with 1 byte less than required fails
    let mut cursor_err = Cursor::new(&wire);
    assert!(read_record_fields(&mut cursor_err, full_len.saturating_sub(1)).is_err());
}

/// Tests decoding valid octal escape sequences in tmux control output into raw bytes.
#[test]
fn test_decode_octal_valid_sequences() {
    let input = b"a\\000\\012\\015\\134\\377";
    let decoded = decode_octal(input, 10).unwrap();
    assert_eq!(decoded, vec![b'a', 0, b'\n', b'\r', b'\\', 255]);

    let plain = b"hello world";
    let decoded_plain = decode_octal(plain, 20).unwrap();
    assert_eq!(decoded_plain, plain);
}

/// Tests that invalid octal sequences (truncated, non-digit, out of range) are rejected.
#[test]
fn test_decode_octal_invalid_escapes() {
    let invalid_cases: &[&[u8]] = &[b"\\", b"\\12", b"\\12x", b"\\400", b"\\999"];

    for case in invalid_cases {
        assert!(
            decode_octal(case, 100).is_err(),
            "expected error for invalid octal escape {case:?}"
        );
    }
}

/// Tests that decode_octal enforces its maximum byte bound.
#[test]
fn test_decode_octal_byte_limit() {
    assert!(decode_octal(b"abc", 2).is_err());
    assert_eq!(decode_octal(b"abc", 3).unwrap(), b"abc");
}

/// Tests UTF-8 multibyte characters (emoji, CJK, accents) preserve exact byte framing.
#[test]
fn test_utf8_multibyte_records() {
    let emoji = "🦀";
    let cjk = "日本語";
    let accent = "café";

    assert_eq!(emoji.len(), 4);
    assert_eq!(cjk.len(), 9);
    assert_eq!(accent.len(), 5);

    let wire = encode_record(&[emoji, cjk, accent]);
    let wire_str = String::from_utf8(wire.clone()).unwrap();

    assert!(wire_str.contains("4:🦀,"));
    assert!(wire_str.contains("9:日本語,"));
    assert!(wire_str.contains("5:café,"));

    let rows = parse_records(&wire, 3).unwrap();
    assert_eq!(rows[0], vec![emoji, cjk, accent]);
}

/// Tests validation rules for canonical session identifiers ($N).
#[test]
fn test_canonical_session_id_validation() {
    for valid in &["$0", "$1", "$42", "$1000"] {
        assert!(SessionID::is_valid(valid));
        let id = SessionID::new(*valid).unwrap();
        assert_eq!(id.as_str(), *valid);
    }

    for invalid in &["", "$", "$01", "$00", "$1x", "1", "@0", "%0", "$4294967296"] {
        assert!(!SessionID::is_valid(invalid));
        assert!(SessionID::new(*invalid).is_err());
    }
}

/// Tests validation rules for canonical window identifiers (@N).
#[test]
fn test_canonical_window_id_validation() {
    for valid in &["@0", "@1", "@12", "@999"] {
        assert!(WindowID::is_valid(valid));
        let id = WindowID::new(*valid).unwrap();
        assert_eq!(id.as_str(), *valid);
    }

    for invalid in &["", "@", "@02", "@00", "@1x", "1", "$0", "%0"] {
        assert!(!WindowID::is_valid(invalid));
        assert!(WindowID::new(*invalid).is_err());
    }
}

/// Tests validation rules for canonical pane identifiers (%N).
#[test]
fn test_canonical_pane_id_validation() {
    for valid in &["%0", "%7", "%42", "%1234"] {
        assert!(PaneID::is_valid(valid));
        let id = PaneID::new(*valid).unwrap();
        assert_eq!(id.as_str(), *valid);
    }

    for invalid in &["", "%", "%099", "%00", "%1x", "1", "invalid", "$0", "@0"] {
        assert!(!PaneID::is_valid(invalid));
        assert!(PaneID::new(*invalid).is_err());
    }
}

/// Tests validation rules for client terminal names.
#[test]
fn test_canonical_client_name_validation() {
    for valid in &["/dev/pts/1", "client0", "/dev/ttys001"] {
        assert!(ClientName::is_valid(valid));
        let name = ClientName::new(*valid).unwrap();
        assert_eq!(name.as_str(), *valid);
    }

    for invalid in &["", "bad\0name", "bad\nname", "bad\rname"] {
        assert!(!ClientName::is_valid(invalid));
        assert!(ClientName::new(*invalid).is_err());
    }
}

/// Tests SelectionInfo coordinate field bounds, defaults, and rectangle flags.
#[test]
fn test_selection_info_coordinates() {
    let default_sel = SelectionInfo::default();
    assert_eq!(default_sel.start_x, 0);
    assert_eq!(default_sel.start_y, 0);
    assert_eq!(default_sel.end_x, 0);
    assert_eq!(default_sel.end_y, 0);
    assert!(!default_sel.rectangle);
    assert_eq!(default_sel.scroll_position, 0);

    let custom_sel = SelectionInfo {
        start_x: 5,
        start_y: 10,
        end_x: 25,
        end_y: 12,
        rectangle: true,
        scroll_position: 100,
    };
    assert_eq!(custom_sel.start_x, 5);
    assert_eq!(custom_sel.start_y, 10);
    assert_eq!(custom_sel.end_x, 25);
    assert_eq!(custom_sel.end_y, 12);
    assert!(custom_sel.rectangle);
    assert_eq!(custom_sel.scroll_position, 100);
}

/// Tests construction of SessionInfo, WindowInfo, PaneInfo, ClientInfo, WindowLinkInfo, and raw field ownership.
#[test]
fn test_typed_records_construction_and_raw_ownership() {
    let mut raw = HashMap::new();
    raw.insert("custom_field".to_string(), "custom_val".to_string());

    let session = SessionInfo {
        id: SessionID::new("$1").unwrap(),
        name: "test-session".to_string(),
        path: "/home/user".to_string(),
        created: 1000,
        activity: 2000,
        attached: 1,
        window_count: 2,
        group: None,
        raw: raw.clone(),
    };
    assert_eq!(session.id.as_str(), "$1");
    assert_eq!(session.name, "test-session");
    assert_eq!(&session.raw["custom_field"], "custom_val");

    let window = WindowInfo {
        id: WindowID::new("@1").unwrap(),
        name: "main".to_string(),
        width: 80,
        height: 24,
        pane_count: 1,
        layout: Layout::default(),
        zoomed: false,
        raw: raw.clone(),
    };
    assert_eq!(window.id.as_str(), "@1");
    assert_eq!(window.name, "main");
    assert_eq!(window.pane_count, 1);

    let pane = PaneInfo {
        id: PaneID::new("%0").unwrap(),
        window_id: WindowID::new("@1").unwrap(),
        session_id: Some(SessionID::new("$1").unwrap()),
        session_name: Some("test-session".to_string()),
        window_name: Some("test-window".to_string()),
        window_index: Some(0),
        index: 0,
        title: "my-title".to_string(),
        current_path: "/home/user".to_string(),
        current_command: "zsh".to_string(),
        pid: Some(1234),
        tty: "/dev/pts/1".to_string(),
        width: 80,
        height: 24,
        left: 0,
        top: 0,
        active: true,
        history_size: 100,
        alternate: false,
        dead: false,
        dead_status: None,
        cursor_x: 0,
        cursor_y: 0,
        mode: None,
        selection: None,
        raw: raw.clone(),
    };
    assert_eq!(pane.id.as_str(), "%0");
    assert_eq!(pane.window_id.as_str(), "@1");
    assert_eq!(pane.width, 80);
    assert_eq!(pane.height, 24);

    let link = WindowLinkInfo {
        session_id: SessionID::new("$1").unwrap(),
        window_id: WindowID::new("@1").unwrap(),
        window_name: "test-win".to_string(),
        index: 0,
        active: true,
        flags: "*".to_string(),
        raw: raw.clone(),
    };
    assert_eq!(link.session_id.as_str(), "$1");
    assert_eq!(link.window_id.as_str(), "@1");
    assert_eq!(link.index, 0);
    assert!(link.active);

    let client = ClientInfo {
        name: ClientName::new("/dev/pts/1").unwrap(),
        tty: "/dev/pts/1".to_string(),
        pid: Some(1234),
        created: 1000,
        activity: 2000,
        width: 80,
        height: 24,
        session_id: Some(SessionID::new("$1").unwrap()),
        control: false,
        read_only: false,
        flags: vec!["read-only".to_string()],
        raw: raw.clone(),
    };
    assert_eq!(client.name.as_str(), "/dev/pts/1");
    assert!(!client.control);
    assert_eq!(client.flags, vec!["read-only".to_string()]);
}
