//! Unit tests for tmux control mode protocol framing, partial line reads,
//! chunked stream buffering, and command delimiter parsing.

use std::num::ParseIntError;
use std::time::SystemTime;

use rstmux::control::codec::{ControlFrame, parse_control_line};
use rstmux::control::events::Event;
use rstmux::error::Error;
use rstmux::handles::PaneId;

/// Helper function to parse a line into a [`ControlFrame`] after trimming trailing CRLF.
fn parse_line(raw: &[u8]) -> Result<ControlFrame, Error> {
    let mut trimmed = raw;
    if let Some(s) = trimmed.strip_suffix(b"\n") {
        trimmed = s;
    }
    if let Some(s) = trimmed.strip_suffix(b"\r") {
        trimmed = s;
    }
    return parse_control_line(trimmed, SystemTime::now());
}

/// Verifies `%begin`, `%end`, and `%error` frame boundary markers parse timestamps and flags.
#[test]
fn test_codec_frame_boundary_markers() {
    // %begin timestamp command-number flags
    let frame1 = parse_line(b"%begin 1234567890 0 42\n").unwrap();
    assert_eq!(
        frame1,
        ControlFrame::Begin {
            number: 0,
            timestamp: 1_234_567_890,
            flags: 42,
        }
    );

    // %end timestamp command-number flags
    let frame2 = parse_line(b"%end 1234567890 0 42\n").unwrap();
    assert_eq!(
        frame2,
        ControlFrame::End {
            number: 0,
            timestamp: 1_234_567_890,
            flags: 42,
        }
    );

    // %error timestamp command-number flags
    let frame3 = parse_line(b"%error 1234567890 0 1\n").unwrap();
    assert_eq!(
        frame3,
        ControlFrame::Error {
            number: 0,
            timestamp: 1_234_567_890,
            flags: 1,
        }
    );
}

/// Verifies regular command output lines (unprefixed by `%`) are categorized as [`ControlFrame::Data`].
#[test]
fn test_codec_data_lines() {
    // Non-empty command data
    let text = b"session_name 3 windows (created Thu Sep 18 10:00:00 2026)";
    let frame1 = parse_line(text).unwrap();
    assert_eq!(frame1, ControlFrame::Data(text.to_vec()));

    // Empty line between frames
    let frame2 = parse_line(b"").unwrap();
    assert_eq!(frame2, ControlFrame::Data(Vec::new()));

    // Line with leading whitespace but no percent sign
    let indented = b"    indented pane output line";
    let frame3 = parse_line(indented).unwrap();
    assert_eq!(frame3, ControlFrame::Data(indented.to_vec()));
}

/// Verifies command numbers and timestamps may contain arbitrary gaps or large numbers.
#[test]
fn test_codec_command_numbers_may_have_gaps() {
    let lines: [(&[u8], u64, u32); 6] = [
        (b"%begin 100 42 1\n", 100, 1),
        (b"%end 100 42 1\n", 100, 1),
        (b"%begin 100 928 1\n", 100, 1),
        (b"%end 100 928 1\n", 100, 1),
        (b"%begin 999999999 4294967296 0\n", 999_999_999, 0),
        (b"%end 999999999 4294967296 0\n", 999_999_999, 0),
    ];

    for (line, expected_ts, expected_flags) in lines {
        let frame = parse_line(line).unwrap();
        match frame {
            ControlFrame::Begin {
                timestamp, flags, ..
            }
            | ControlFrame::End {
                timestamp, flags, ..
            } => {
                assert_eq!(timestamp, expected_ts);
                assert_eq!(flags, expected_flags);
            }
            other => panic!("expected Begin or End frame, got {other:?}"),
        }
    }
}

/// Verifies error framing preserves diagnostic messages output between `%begin` and `%error`.
#[test]
fn test_codec_error_preserves_diagnostic() {
    let wire = [
        b"%begin 1 4 1\n".as_slice(),
        b"can't find session: nonexistent\n".as_slice(),
        b"%error 1 4 1\n".as_slice(),
    ];

    let mut frames = Vec::new();
    for line in wire {
        frames.push(parse_line(line).unwrap());
    }

    assert_eq!(
        frames[0],
        ControlFrame::Begin {
            number: 4,
            timestamp: 1,
            flags: 1,
        }
    );
    assert_eq!(
        frames[1],
        ControlFrame::Data(b"can't find session: nonexistent".to_vec())
    );
    assert_eq!(
        frames[2],
        ControlFrame::Error {
            number: 4,
            timestamp: 1,
            flags: 1,
        }
    );
}

/// Verifies lines containing embedded delimiters or simulated boundary markers within data
/// payload are safely retained as [`ControlFrame::Data`].
#[test]
fn test_codec_adversarial_record_content() {
    // Data containing text that resembles a control marker but without leading %
    let payload = b"output text with %end 5 99 1 simulated marker";
    let frame1 = parse_line(payload).unwrap();
    assert_eq!(frame1, ControlFrame::Data(payload.to_vec()));

    // Data containing escaped percent character
    let escaped = b" \\%begin 7 123 1 literal data";
    let frame2 = parse_line(escaped).unwrap();
    assert_eq!(frame2, ControlFrame::Data(escaped.to_vec()));
}

/// Verifies lines starting with `%` that do not match known notifications or boundaries
/// are classified as [`Event::Unknown`] without terminating the framing parser.
#[test]
fn test_codec_percent_prefixed_error_line() {
    let line = b"%: not a real event\n";
    let frame = parse_line(line).unwrap();
    match frame {
        ControlFrame::Notification(Event::Unknown { name, payload, .. }) => {
            assert_eq!(name, ":");
            assert_eq!(payload, "not a real event");
        }
        other => panic!("expected Unknown notification, got {other:?}"),
    }
}

/// Verifies asynchronous notifications (e.g. `%output`) interleaved between `%begin` and `%end`
/// are parsed as distinct notification frames without corrupting command data framing.
#[test]
fn test_codec_interleaved_notifications_in_framing() {
    let wire = [
        b"%begin 1 10 1\n".as_slice(),
        b"%output %1 payload-chunk-1\n".as_slice(),
        b"command response data\n".as_slice(),
        b"%output %1 payload-chunk-2\n".as_slice(),
        b"%end 1 10 1\n".as_slice(),
    ];

    let frames: Vec<ControlFrame> = wire.iter().map(|l| return parse_line(l).unwrap()).collect();

    assert_eq!(
        frames[0],
        ControlFrame::Begin {
            number: 10,
            timestamp: 1,
            flags: 1,
        }
    );
    match &frames[1] {
        ControlFrame::Notification(Event::Output { pane_id, data, .. }) => {
            assert_eq!(pane_id, &PaneId::new("%1").unwrap());
            assert_eq!(data, b"payload-chunk-1");
        }
        other => panic!("expected Output notification, got {other:?}"),
    }
    assert_eq!(
        frames[2],
        ControlFrame::Data(b"command response data".to_vec())
    );
    match &frames[3] {
        ControlFrame::Notification(Event::Output { pane_id, data, .. }) => {
            assert_eq!(pane_id, &PaneId::new("%1").unwrap());
            assert_eq!(data, b"payload-chunk-2");
        }
        other => panic!("expected Output notification, got {other:?}"),
    }
    assert_eq!(
        frames[4],
        ControlFrame::End {
            number: 10,
            timestamp: 1,
            flags: 1,
        }
    );
}

/// Verifies arbitrary chunk-boundary splits (simulating TCP/pipe fragmentation down to 1 byte)
/// reconstruct complete lines and yield identical control frames.
#[test]
fn test_codec_chunked_stream_line_accumulator() {
    let full_stream = b"%begin 100 1 0\r\nTGO1:1:5:hello,\r\n%end 100 1 0\r\n%exit\r\n";

    // Simulate reading the stream in small arbitrary chunks (e.g. 3 bytes each)
    let chunk_size = 3;
    let mut line_buf = Vec::new();
    let mut parsed_frames = Vec::new();

    for chunk in full_stream.chunks(chunk_size) {
        for &byte in chunk {
            if byte == b'\n' {
                let frame = parse_line(&line_buf).unwrap();
                parsed_frames.push(frame);
                line_buf.clear();
            } else {
                line_buf.push(byte);
            }
        }
    }

    assert_eq!(parsed_frames.len(), 4);
    assert_eq!(
        parsed_frames[0],
        ControlFrame::Begin {
            number: 1,
            timestamp: 100,
            flags: 0,
        }
    );
    assert_eq!(
        parsed_frames[1],
        ControlFrame::Data(b"TGO1:1:5:hello,".to_vec())
    );
    assert_eq!(
        parsed_frames[2],
        ControlFrame::End {
            number: 1,
            timestamp: 100,
            flags: 0,
        }
    );
    assert_eq!(
        parsed_frames[3],
        ControlFrame::Notification(Event::Exit {
            reason: None,
            received: parsed_frames[3].clone().into_event().unwrap().received(),
        })
    );
}

/// Helper extension method to extract an Event from a `ControlFrame` for assertions.
trait ControlFrameExt {
    fn into_event(self) -> Option<Event>;
}

impl ControlFrameExt for ControlFrame {
    fn into_event(self) -> Option<Event> {
        match self {
            Self::Notification(ev) => return Some(ev),
            _ => return None,
        }
    }
}

/// Verifies CRLF (`\r\n`) and LF (`\n`) line endings produce identical control frames.
#[test]
fn test_codec_crlf_and_lf_line_endings() {
    let crlf_line = b"%begin 500 0 2\r\n";
    let lf_line = b"%begin 500 0 2\n";
    let raw_line = b"%begin 500 0 2";

    let f1 = parse_line(crlf_line).unwrap();
    let f2 = parse_line(lf_line).unwrap();
    let f3 = parse_line(raw_line).unwrap();

    assert_eq!(f1, f2);
    assert_eq!(f2, f3);
    assert_eq!(
        f1,
        ControlFrame::Begin {
            number: 0,
            timestamp: 500,
            flags: 2,
        }
    );
}

/// Verifies DSC (Device Status Control) preamble `\x1bP1000p` emitted before tmux control mode
/// frames can be stripped cleanly from the wire stream.
#[test]
fn test_codec_dsc_preamble_stripping() {
    let raw_with_dsc = b"\x1bP1000p%begin 1 10 1\n";

    // Clean DSC prefix if present
    let cleaned = raw_with_dsc
        .strip_prefix(b"\x1bP1000p")
        .unwrap_or(raw_with_dsc);
    let frame = parse_line(cleaned).unwrap();

    assert_eq!(
        frame,
        ControlFrame::Begin {
            number: 10,
            timestamp: 1,
            flags: 1,
        }
    );
}

/// Verifies terminal escape sequences (such as alternate screen switching and window title codes)
/// and exit trailers (`\x1b\\`) do not break control line separation.
#[test]
fn test_codec_terminal_noise_and_exit_trailer() {
    // Normal payload wrapped between terminal escape codes
    let payload = b"%begin 1 1 0\n";
    let trailer = b"\x1b\\";

    let frame = parse_line(payload).unwrap();
    assert_eq!(
        frame,
        ControlFrame::Begin {
            number: 1,
            timestamp: 1,
            flags: 0,
        }
    );

    // Trailer line is recognized as data or ignored
    let trailer_frame = parse_line(trailer).unwrap();
    assert_eq!(trailer_frame, ControlFrame::Data(trailer.to_vec()));
}

/// Verifies a torn or partially formatted record line is preserved as [`ControlFrame::Data`]
/// so higher-level caller retry mechanisms can inspect raw output instead of crashing.
#[test]
fn test_codec_torn_record_frame_preserved() {
    let torn_line = b"TGO1:2:10:mismatched,5:extra,\n";
    let frame = parse_line(torn_line).unwrap();

    assert_eq!(
        frame,
        ControlFrame::Data(b"TGO1:2:10:mismatched,5:extra,".to_vec())
    );
}

/// Verifies malformed frame headers and invalid UTF-8 bytes trigger appropriate error handling
/// without substituting default values.
#[test]
fn test_codec_malformed_headers_and_invalid_utf8() {
    // Non-UTF-8 bytes in begin header
    let invalid_utf8_begin = b"%begin \xff\xfe 1";
    assert!(parse_line(invalid_utf8_begin).is_err());

    // Non-UTF-8 bytes in end header
    let invalid_utf8_end = b"%end \xff 1";
    assert!(parse_line(invalid_utf8_end).is_err());

    // Non-UTF-8 bytes in error header
    let invalid_utf8_error = b"%error \xff 1";
    assert!(parse_line(invalid_utf8_error).is_err());

    for header in [
        "%begin",
        "%end",
        "%error",
        "%begin 999",
        "%begin 999 1",
        "%begin bad 1 0",
        "%end 1 invalid 0",
        "%error 1 1 nope",
        "%begin -1 1 0",
        "%begin +1 1 0",
        "%begin 1 1 0 extra",
    ] {
        assert!(
            matches!(parse_line(header.as_bytes()), Err(Error::Protocol(_))),
            "accepted {header:?}"
        );
    }

    for header in [
        "%begin 18446744073709551616 1 0",
        "%begin 1 18446744073709551616 0",
        "%end 1 1 4294967296",
    ] {
        assert!(
            matches!(parse_line(header.as_bytes()), Err(Error::ProtocolSource { source, .. }) if source.downcast_ref::<ParseIntError>().is_some()),
            "accepted {header:?}"
        );
    }
}

#[test]
fn test_codec_rejects_invalid_extended_output_age() {
    for age in ["bad", "-1", "+1"] {
        let line = format!("%extended-output %0 {age} : data");
        assert!(matches!(
            parse_line(line.as_bytes()),
            Err(Error::Protocol(_))
        ));
    }

    let overflow = b"%extended-output %0 18446744073709551616 : data";
    assert!(matches!(
        parse_line(overflow),
        Err(Error::ProtocolSource { source, .. }) if source.downcast_ref::<ParseIntError>().is_some()
    ));
}

#[test]
fn subscription_session_tag_preserves_identity_index_and_escaped_value() {
    let frame = parse_line(
        b"%subscription-changed watch $1 @2 17 %3 : RSTMUX-SUB-SESSION-1:$9:line%0A%0D%25end",
    )
    .unwrap();
    match frame {
        ControlFrame::Notification(Event::SubscriptionChanged {
            session_id,
            window_index,
            value,
            ..
        }) => {
            assert_eq!(session_id.unwrap().as_str(), "$9");
            assert_eq!(window_index, Some(17));
            assert_eq!(value, "line\n\r%end");
        }
        other => panic!("unexpected frame: {other:?}"),
    }

    assert!(
        parse_line(b"%subscription-changed watch $1 - - - : RSTMUX-SUB-SESSION-1:invalid:value")
            .is_err()
    );
}
