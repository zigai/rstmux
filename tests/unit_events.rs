//! Unit tests for tmux control mode event decoding, raw notification framing,
//! property accessors, and event stream subscription primitives.

use std::time::{Duration, SystemTime};

use rstmux::control::codec::{ControlFrame, parse_control_line};
use rstmux::control::events::Event;
use rstmux::control::{ControlOptions, EventOptions, RecvTimeoutError};
use rstmux::error::Error;
use rstmux::handles::{ClientName, PaneId, SessionId, WindowId};
use rstmux::layout::Layout;
use rstmux::testing::TmuxTestServer;

/// Helper function to parse a control notification line into an [`Event`],
/// stripping optional trailing newline / carriage return characters.
fn decode_event(line: &[u8]) -> Result<Event, Error> {
    let mut trimmed = line;
    if let Some(stripped) = trimmed.strip_suffix(b"\n") {
        trimmed = stripped;
    }
    if let Some(stripped) = trimmed.strip_suffix(b"\r") {
        trimmed = stripped;
    }
    match parse_control_line(trimmed, SystemTime::now())? {
        ControlFrame::Notification(ev) => return Ok(ev),
        other => {
            return Err(Error::Protocol(format!(
                "expected notification frame, got {other:?}"
            )));
        }
    }
}

/// Verifies `%client-detached` and `%client-session-changed` event notifications
/// correctly decode client names, session identifiers, and session titles.
#[test]
fn test_decode_client_events() {
    // %client-detached
    let line1 = b"%client-detached /dev/pts/1\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "client-detached");
    match ev1 {
        Event::ClientDetached { client, .. } => {
            assert_eq!(client, ClientName::new("/dev/pts/1").unwrap());
            assert_eq!(client.as_str(), "/dev/pts/1");
        }
        other => panic!("expected ClientDetached, got {other:?}"),
    }

    // %client-session-changed
    let line2 = b"%client-session-changed /dev/pts/2 $1 my-session\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "client-session-changed");
    match ev2 {
        Event::ClientSessionChanged {
            client,
            session_id,
            name,
            ..
        } => {
            assert_eq!(client, ClientName::new("/dev/pts/2").unwrap());
            assert_eq!(session_id, SessionId::new("$1").unwrap());
            assert_eq!(name, "my-session");
        }
        other => panic!("expected ClientSessionChanged, got {other:?}"),
    }
}

/// Verifies `%config-error` and `%message` event notifications preserve error
/// descriptions and server diagnostic messages verbatim.
#[test]
fn test_decode_config_error_and_message_events() {
    // %config-error
    let line1 = b"%config-error bad syntax in conf line 42\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "config-error");
    match ev1 {
        Event::ConfigError { error, .. } => {
            assert_eq!(error, "bad syntax in conf line 42");
        }
        other => panic!("expected ConfigError, got {other:?}"),
    }

    // %message
    let line2 = b"%message server reloaded successfully\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "message");
    match ev2 {
        Event::Message { message, .. } => {
            assert_eq!(message, "server reloaded successfully");
        }
        other => panic!("expected Message, got {other:?}"),
    }
}

/// Verifies `%pause` and `%continue` notifications decode the target pane identifier
/// when pane output rate-limiting or backpressure triggers.
#[test]
fn test_decode_pause_and_continue_events() {
    // %pause
    let line1 = b"%pause %4\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "pause");
    match ev1 {
        Event::Pause { pane_id, .. } => {
            assert_eq!(pane_id, PaneId::new("%4").unwrap());
        }
        other => panic!("expected Pause, got {other:?}"),
    }

    // %continue
    let line2 = b"%continue %7\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "continue");
    match ev2 {
        Event::Continue { pane_id, .. } => {
            assert_eq!(pane_id, PaneId::new("%7").unwrap());
        }
        other => panic!("expected Continue, got {other:?}"),
    }
}

/// Verifies `%exit` notifications decode optional termination reasons or report
/// `None` when tmux exits without an explicit exit message.
#[test]
fn test_decode_exit_events() {
    // %exit with reason
    let line1 = b"%exit normal shutdown by user\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "exit");
    match ev1 {
        Event::Exit { reason, .. } => {
            assert_eq!(reason, Some("normal shutdown by user".to_string()));
        }
        other => panic!("expected Exit, got {other:?}"),
    }

    // %exit without reason
    let line2 = b"%exit\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "exit");
    match ev2 {
        Event::Exit { reason, .. } => {
            assert_eq!(reason, None);
        }
        other => panic!("expected Exit, got {other:?}"),
    }
}

/// Verifies `%extended-output` notifications decode pane ID, age metadata in milliseconds,
/// and unescape octal data payloads correctly.
#[test]
fn test_decode_extended_output_events() {
    // %extended-output with age metadata and octal data
    let line1 = b"%extended-output %1 1250 : hello\\012world\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "extended-output");
    match ev1 {
        Event::ExtendedOutput {
            pane_id,
            age_ms,
            data,
            ..
        } => {
            assert_eq!(pane_id, PaneId::new("%1").unwrap());
            assert_eq!(age_ms, Some(1250));
            assert_eq!(data, b"hello\nworld");
        }
        other => panic!("expected ExtendedOutput, got {other:?}"),
    }

    // %extended-output with bare pane ID without colon delimiter
    let line2 = b"%extended-output %2\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "extended-output");
    match ev2 {
        Event::ExtendedOutput {
            pane_id,
            age_ms,
            data,
            ..
        } => {
            assert_eq!(pane_id, PaneId::new("%2").unwrap());
            assert_eq!(age_ms, None);
            assert!(data.is_empty());
        }
        other => panic!("expected ExtendedOutput, got {other:?}"),
    }
}

/// Verifies `%layout-change` notifications parse window IDs, serialized layouts,
/// visible layouts, and window status flags.
#[test]
fn test_decode_layout_change_events() {
    const LAYOUT_STR: &str = "a87f,100x30,0,0,2";

    // Layout change with full fields including visible layout and flags
    let line1 = format!("%layout-change @1 {LAYOUT_STR} {LAYOUT_STR} *Z\n");
    let ev1 = decode_event(line1.as_bytes()).unwrap();
    assert_eq!(ev1.raw_name(), "layout-change");
    match ev1 {
        Event::LayoutChange {
            window_id,
            layout,
            visible_layout,
            flags,
            ..
        } => {
            assert_eq!(window_id, WindowId::new("@1").unwrap());
            assert_eq!(layout, Layout::new(LAYOUT_STR).unwrap());
            assert_eq!(visible_layout, Some(Layout::new(LAYOUT_STR).unwrap()));
            assert_eq!(flags, "*Z");
        }
        other => panic!("expected LayoutChange, got {other:?}"),
    }

    // Minimal layout change without visible layout or flags
    let line2 = format!("%layout-change @2 {LAYOUT_STR}\n");
    let ev2 = decode_event(line2.as_bytes()).unwrap();
    assert_eq!(ev2.raw_name(), "layout-change");
    match ev2 {
        Event::LayoutChange {
            window_id,
            layout,
            visible_layout,
            flags,
            ..
        } => {
            assert_eq!(window_id, WindowId::new("@2").unwrap());
            assert_eq!(layout, Layout::new(LAYOUT_STR).unwrap());
            assert_eq!(visible_layout, None);
            assert!(flags.is_empty());
        }
        other => panic!("expected LayoutChange, got {other:?}"),
    }
}

/// Verifies `%output` notifications correctly unescape octal escape sequences,
/// preserve arbitrary binary bytes, and handle empty pane output.
#[test]
fn test_decode_output_event_variants() {
    // Output with octal newline
    let line1 = b"%output %0 hello\\012world\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "output");
    match ev1 {
        Event::Output { pane_id, data, .. } => {
            assert_eq!(pane_id, PaneId::new("%0").unwrap());
            assert_eq!(data, b"hello\nworld");
        }
        other => panic!("expected Output, got {other:?}"),
    }

    // Output with arbitrary octal binary bytes (\000 and \377)
    let line2 = b"%output %7 a\\000\\377\n";
    let ev2 = decode_event(line2).unwrap();
    match ev2 {
        Event::Output { pane_id, data, .. } => {
            assert_eq!(pane_id, PaneId::new("%7").unwrap());
            assert_eq!(data, vec![b'a', 0, 255]);
        }
        other => panic!("expected Output, got {other:?}"),
    }

    // Empty output notification
    let line3 = b"%output %1\n";
    let ev3 = decode_event(line3).unwrap();
    match ev3 {
        Event::Output { pane_id, data, .. } => {
            assert_eq!(pane_id, PaneId::new("%1").unwrap());
            assert!(data.is_empty());
        }
        other => panic!("expected Output, got {other:?}"),
    }
}

/// Verifies `%pane-mode-changed` notifications decode the affected pane identifier.
#[test]
fn test_decode_pane_mode_changed_event() {
    let line = b"%pane-mode-changed %5\n";
    let ev = decode_event(line).unwrap();
    assert_eq!(ev.raw_name(), "pane-mode-changed");
    match ev {
        Event::PaneModeChanged { pane_id, .. } => {
            assert_eq!(pane_id, PaneId::new("%5").unwrap());
        }
        other => panic!("expected PaneModeChanged, got {other:?}"),
    }
}

/// Verifies `%paste-buffer-changed` and `%paste-buffer-deleted` notifications decode buffer names.
#[test]
fn test_decode_paste_buffer_events() {
    // Buffer changed
    let line1 = b"%paste-buffer-changed buffer1\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "paste-buffer-changed");
    match ev1 {
        Event::PasteBufferChanged { name, .. } => {
            assert_eq!(name, "buffer1");
        }
        other => panic!("expected PasteBufferChanged, got {other:?}"),
    }

    // Buffer deleted
    let line2 = b"%paste-buffer-deleted buffer1\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "paste-buffer-deleted");
    match ev2 {
        Event::PasteBufferDeleted { name, .. } => {
            assert_eq!(name, "buffer1");
        }
        other => panic!("expected PasteBufferDeleted, got {other:?}"),
    }
}

/// Verifies `%session-changed`, `%session-window-changed`, and `%sessions-changed`
/// notifications decode session IDs, names, and active window linkages.
#[test]
fn test_decode_session_changed_and_window_changed_events() {
    // %session-changed
    let line1 = b"%session-changed $0 s1\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "session-changed");
    match ev1 {
        Event::SessionChanged {
            session_id, name, ..
        } => {
            assert_eq!(session_id, SessionId::new("$0").unwrap());
            assert_eq!(name, "s1");
        }
        other => panic!("expected SessionChanged, got {other:?}"),
    }

    // %session-window-changed
    let line2 = b"%session-window-changed $1 @3\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "session-window-changed");
    match ev2 {
        Event::SessionWindowChanged {
            session_id,
            window_id,
            ..
        } => {
            assert_eq!(session_id, SessionId::new("$1").unwrap());
            assert_eq!(window_id, WindowId::new("@3").unwrap());
        }
        other => panic!("expected SessionWindowChanged, got {other:?}"),
    }

    // %sessions-changed
    let line3 = b"%sessions-changed\n";
    let ev3 = decode_event(line3).unwrap();
    assert_eq!(ev3.raw_name(), "sessions-changed");
    match ev3 {
        Event::SessionsChanged { .. } => {}
        other => panic!("expected SessionsChanged, got {other:?}"),
    }
}

/// Verifies `%session-renamed` decodes properly both when given a single session name
/// and when given session ID followed by the new session name.
#[test]
fn test_decode_session_renamed_variants() {
    // Single name argument
    let line1 = b"%session-renamed work-session\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "session-renamed");
    match ev1 {
        Event::SessionRenamed { name, .. } => {
            assert_eq!(name, "work-session");
        }
        other => panic!("expected SessionRenamed, got {other:?}"),
    }

    // Session ID plus name argument
    let line2 = b"%session-renamed $0 project-dev\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "session-renamed");
    match ev2 {
        Event::SessionRenamed { name, .. } => {
            assert_eq!(name, "project-dev");
        }
        other => panic!("expected SessionRenamed, got {other:?}"),
    }
}

/// Verifies `%subscription-changed` notifications decode fully populated scopes
/// as well as sparse subscription scopes (using `-` placeholders).
#[test]
fn test_decode_subscription_changed_events() {
    // Full subscription metadata with window index
    let line1 = b"%subscription-changed mysub $1 @2 3 %4 : hello\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "subscription-changed");
    match ev1 {
        Event::SubscriptionChanged {
            name,
            session_id,
            window_id,
            pane_id,
            value,
            ..
        } => {
            assert_eq!(name, "mysub");
            assert_eq!(session_id, Some(SessionId::new("$1").unwrap()));
            assert_eq!(window_id, Some(WindowId::new("@2").unwrap()));
            assert_eq!(pane_id, Some(PaneId::new("%4").unwrap()));
            assert_eq!(value, "hello");
        }
        other => panic!("expected SubscriptionChanged, got {other:?}"),
    }

    // Sparse subscription with '-' placeholders
    let line2 = b"%subscription-changed sess_sub $1 - - - : sess_val\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "subscription-changed");
    match ev2 {
        Event::SubscriptionChanged {
            name,
            session_id,
            window_id,
            pane_id,
            value,
            ..
        } => {
            assert_eq!(name, "sess_sub");
            assert_eq!(session_id, Some(SessionId::new("$1").unwrap()));
            assert_eq!(window_id, None);
            assert_eq!(pane_id, None);
            assert_eq!(value, "sess_val");
        }
        other => panic!("expected SubscriptionChanged, got {other:?}"),
    }
}

/// Verifies `%unlinked-window-add`, `%unlinked-window-close`, and `%unlinked-window-renamed`
/// notifications decode the target window identifier.
#[test]
fn test_decode_unlinked_window_events() {
    // Unlinked window add
    let line1 = b"%unlinked-window-add @5\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "unlinked-window-add");
    match ev1 {
        Event::UnlinkedWindowAdd { window_id, .. } => {
            assert_eq!(window_id, WindowId::new("@5").unwrap());
        }
        other => panic!("expected UnlinkedWindowAdd, got {other:?}"),
    }

    // Unlinked window close
    let line2 = b"%unlinked-window-close @6\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "unlinked-window-close");
    match ev2 {
        Event::UnlinkedWindowClose { window_id, .. } => {
            assert_eq!(window_id, WindowId::new("@6").unwrap());
        }
        other => panic!("expected UnlinkedWindowClose, got {other:?}"),
    }

    // Unlinked window renamed
    let line3 = b"%unlinked-window-renamed @7\n";
    let ev3 = decode_event(line3).unwrap();
    assert_eq!(ev3.raw_name(), "unlinked-window-renamed");
    match ev3 {
        Event::UnlinkedWindowRenamed { window_id, .. } => {
            assert_eq!(window_id, WindowId::new("@7").unwrap());
        }
        other => panic!("expected UnlinkedWindowRenamed, got {other:?}"),
    }
}

/// Verifies window lifecycle notifications (`%window-add`, `%window-close`,
/// `%window-pane-changed`, and `%window-renamed`).
#[test]
fn test_decode_window_lifecycle_events() {
    // %window-add
    let line1 = b"%window-add @3 my-window\n";
    let ev1 = decode_event(line1).unwrap();
    assert_eq!(ev1.raw_name(), "window-add");
    match ev1 {
        Event::WindowAdd { window_id, .. } => {
            assert_eq!(window_id, WindowId::new("@3").unwrap());
        }
        other => panic!("expected WindowAdd, got {other:?}"),
    }

    // %window-close
    let line2 = b"%window-close @3\n";
    let ev2 = decode_event(line2).unwrap();
    assert_eq!(ev2.raw_name(), "window-close");
    match ev2 {
        Event::WindowClose { window_id, .. } => {
            assert_eq!(window_id, WindowId::new("@3").unwrap());
        }
        other => panic!("expected WindowClose, got {other:?}"),
    }

    // %window-pane-changed
    let line3 = b"%window-pane-changed @3 %7\n";
    let ev3 = decode_event(line3).unwrap();
    assert_eq!(ev3.raw_name(), "window-pane-changed");
    match ev3 {
        Event::WindowPaneChanged {
            window_id, pane_id, ..
        } => {
            assert_eq!(window_id, WindowId::new("@3").unwrap());
            assert_eq!(pane_id, PaneId::new("%7").unwrap());
        }
        other => panic!("expected WindowPaneChanged, got {other:?}"),
    }

    // %window-renamed
    let line4 = b"%window-renamed @2 new-name\n";
    let ev4 = decode_event(line4).unwrap();
    assert_eq!(ev4.raw_name(), "window-renamed");
    match ev4 {
        Event::WindowRenamed {
            window_id, name, ..
        } => {
            assert_eq!(window_id, WindowId::new("@2").unwrap());
            assert_eq!(name, "new-name");
        }
        other => panic!("expected WindowRenamed, got {other:?}"),
    }
}

/// Verifies unknown or forward-compatible notifications preserve the notification name
/// and raw payload text in [`Event::Unknown`].
#[test]
fn test_decode_unknown_notification_event() {
    let line = b"%future-event untouched payload data\n";
    let ev = decode_event(line).unwrap();
    assert_eq!(ev.raw_name(), "future-event");
    assert_eq!(format!("{ev}"), "%future-event");
    match ev {
        Event::Unknown { name, payload, .. } => {
            assert_eq!(name, "future-event");
            assert_eq!(payload, "untouched payload data");
        }
        other => panic!("expected Unknown event, got {other:?}"),
    }
}

/// Verifies CRLF (`\r\n`) line endings are normalized cleanly without leaving trailing
/// carriage return bytes in parsed payloads.
#[test]
fn test_decode_event_crlf_normalization() {
    let line = b"%session-changed $0 s1\r\n";
    let ev = decode_event(line).unwrap();
    match ev {
        Event::SessionChanged {
            session_id, name, ..
        } => {
            assert_eq!(session_id, SessionId::new("$0").unwrap());
            assert_eq!(name, "s1");
        }
        other => panic!("expected SessionChanged, got {other:?}"),
    }
}

/// Verifies `raw_name()` and `Display` implementations across all known event variants.
#[test]
fn test_event_raw_name_display_and_timestamp() {
    let test_cases: &[(&[u8], &str)] = &[
        (b"%client-detached /dev/pts/1", "client-detached"),
        (
            b"%client-session-changed /dev/pts/1 $0 s1",
            "client-session-changed",
        ),
        (b"%config-error err", "config-error"),
        (b"%continue %1", "continue"),
        (b"%exit", "exit"),
        (b"%extended-output %1", "extended-output"),
        (b"%layout-change @1 tiled", "layout-change"),
        (b"%message msg", "message"),
        (b"%output %1 data", "output"),
        (b"%pane-mode-changed %1", "pane-mode-changed"),
        (b"%paste-buffer-changed buf", "paste-buffer-changed"),
        (b"%paste-buffer-deleted buf", "paste-buffer-deleted"),
        (b"%pause %1", "pause"),
        (b"%session-changed $0 s0", "session-changed"),
        (b"%session-renamed s0", "session-renamed"),
        (b"%session-window-changed $0 @0", "session-window-changed"),
        (b"%sessions-changed", "sessions-changed"),
        (
            b"%subscription-changed sub $0 - - - : val",
            "subscription-changed",
        ),
        (b"%unlinked-window-add @0", "unlinked-window-add"),
        (b"%unlinked-window-close @0", "unlinked-window-close"),
        (b"%unlinked-window-renamed @0", "unlinked-window-renamed"),
        (b"%window-add @0 win", "window-add"),
        (b"%window-close @0", "window-close"),
        (b"%window-pane-changed @0 %0", "window-pane-changed"),
        (b"%window-renamed @0 win", "window-renamed"),
    ];

    let now_before = SystemTime::now();

    for &(line, expected_name) in test_cases {
        let ev = decode_event(line).unwrap();
        assert_eq!(ev.raw_name(), expected_name);
        assert_eq!(format!("{ev}"), format!("%{expected_name}"));
        assert!(ev.received() >= now_before);
    }
}

/// Verifies malformed event syntax (e.g. invalid identifiers or non-UTF-8 bytes)
/// returns appropriate errors instead of panicking.
#[test]
fn test_decode_event_error_cases() {
    // Invalid window ID
    assert!(decode_event(b"%window-add invalid_window_id\n").is_err());

    // Invalid session ID
    assert!(decode_event(b"%session-changed invalid_sess_id name\n").is_err());

    // Invalid pane ID
    assert!(decode_event(b"%continue not_a_pane\n").is_err());

    // Empty client name
    assert!(decode_event(b"%client-detached \n").is_err());

    // Non-UTF-8 bytes in notification line
    let invalid_utf8 = b"%\xff\xfe invalid utf8\n";
    assert!(matches!(
        decode_event(invalid_utf8),
        Err(Error::Protocol(_))
    ));
}

/// Verifies [`rstmux::control::EventStream`] subscription, timeout, and channel primitives
/// against an active control mode connection.
#[test]
fn test_event_stream_channel_operations() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();

    let stream = conn.events(EventOptions::default()).unwrap();

    // With no events pending, recv_timeout returns Err(RecvTimeoutError::Timeout) on timeout
    assert_eq!(
        stream.recv_timeout(Duration::from_millis(50)),
        Err(RecvTimeoutError::Timeout)
    );

    // Trigger an event: rename session
    sess.rename("stream-test-sess").unwrap();

    // Read with timeout should receive the event
    let mut received_event = false;
    for _ in 0..20 {
        if let Ok(ev) = stream.recv_timeout(Duration::from_millis(100)) {
            if matches!(
                ev,
                Event::SessionRenamed { .. } | Event::SessionChanged { .. }
            ) {
                received_event = true;
                break;
            }
        }
    }
    assert!(
        received_event,
        "expected to observe session rename or change event on stream"
    );

    conn.close().unwrap();
}
