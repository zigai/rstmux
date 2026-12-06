//! Integration tests for control mode format watch subscriptions and event notifications.

use std::time::{Duration, Instant};

use rstmux::control::{ControlOptions, Event, EventOptions, EventStream, SubscriptionTarget};
use rstmux::create::{Direction, SplitOptions};
use rstmux::error::Error;
use rstmux::handles::PaneId;
use rstmux::options::SetOptionOptions;
use rstmux::testing::TmuxTestServer;

/// Verifies format watch subscription receives updates when pane title changes.
#[test]
fn test_subscription_format_watch_pane_title() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = win.active_pane().unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    conn.watch_format(
        "watched_title",
        SubscriptionTarget::Pane(&pane),
        "#{pane_title}",
    )
    .unwrap();

    // Trigger title change
    pane.set_title("title_alpha").unwrap();

    // Await subscription changed notification
    let mut saw_sub = false;
    for _ in 0..20 {
        if let Ok(Event::SubscriptionChanged {
            name,
            value,
            pane_id,
            ..
        }) = stream.recv_timeout(Duration::from_millis(300))
            && name == "watched_title"
            && value == "title_alpha"
        {
            assert_eq!(pane_id.as_ref(), Some(pane.id()));
            saw_sub = true;
            break;
        }
    }

    assert!(
        saw_sub,
        "expected subscription-changed event for title_alpha"
    );
    conn.close().unwrap();

    return;
}

/// Verifies unwatching a format subscription stops emitting events, proven via barrier subscription.
#[test]
fn test_subscription_unwatch_format() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = win.active_pane().unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // 1. Register watch
    conn.watch_format(
        "unwatch_target",
        SubscriptionTarget::Pane(&pane),
        "#{pane_title}",
    )
    .unwrap();

    pane.set_title("phase1").unwrap();

    let mut saw_phase1 = false;
    for _ in 0..20 {
        if let Ok(Event::SubscriptionChanged { name, value, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && name == "unwatch_target"
            && value == "phase1"
        {
            saw_phase1 = true;
            break;
        }
    }
    assert!(saw_phase1, "failed to receive phase1 event");

    // 2. Unwatch target format
    conn.unwatch_format("unwatch_target").unwrap();

    // 3. Register barrier watch to establish causal synchronization
    conn.watch_format("barrier", SubscriptionTarget::AllPanes, "#{pane_title}")
        .unwrap();

    pane.set_title("phase2").unwrap();

    let mut saw_barrier = false;
    let mut saw_unwatched_phase2 = false;

    for _ in 0..30 {
        if let Ok(Event::SubscriptionChanged { name, value, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
        {
            if name == "unwatch_target" && value == "phase2" {
                saw_unwatched_phase2 = true;
            }
            if name == "barrier" && value == "phase2" {
                saw_barrier = true;
                break;
            }
        }
    }

    assert!(saw_barrier, "barrier subscription event was not received");
    assert!(
        !saw_unwatched_phase2,
        "unwatched subscription unexpectedly received event after removal"
    );

    conn.close().unwrap();

    return;
}

/// Verifies re-registering the same subscription name with a different format replaces the previous watch.
#[test]
fn test_subscription_reregister_replacement() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = win.active_pane().unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // Initial registration
    conn.watch_format(
        "replace_target",
        SubscriptionTarget::AllPanes,
        "#{pane_title}",
    )
    .unwrap();

    pane.set_title("first_title").unwrap();

    let mut saw_first = false;
    for _ in 0..20 {
        if let Ok(Event::SubscriptionChanged { name, value, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && name == "replace_target"
            && value == "first_title"
        {
            saw_first = true;
            break;
        }
    }
    assert!(saw_first, "expected initial subscription event");

    // Re-register with compound format
    conn.watch_format(
        "replace_target",
        SubscriptionTarget::AllPanes,
        "#{pane_id}:#{pane_title}",
    )
    .unwrap();

    pane.set_title("second_title").unwrap();

    let expected_pattern = format!("{}:second_title", pane.id().as_str());

    let mut saw_replaced = false;
    for _ in 0..20 {
        if let Ok(Event::SubscriptionChanged { name, value, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && name == "replace_target"
            && value == expected_pattern
        {
            saw_replaced = true;
            break;
        }
    }

    assert!(
        saw_replaced,
        "expected replaced subscription event matching '{expected_pattern}'"
    );
    conn.close().unwrap();

    return;
}

/// Verifies `TargetAllPanes` (%*) subscription matches title changes on newly split panes.
#[test]
fn test_subscription_target_all_panes() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane1 = win.active_pane().unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // Target all panes, including panes created after the subscription.
    conn.watch_format(
        "all_panes_watch",
        SubscriptionTarget::AllPanes,
        "#{pane_title}",
    )
    .unwrap();

    // Split pane to produce pane 2
    let pane2 = pane1
        .split(SplitOptions::default().direction(Direction::Horizontal))
        .unwrap();

    pane2.set_title("pane_two_special").unwrap();

    let mut saw_pane2_event = false;
    for _ in 0..20 {
        if let Ok(Event::SubscriptionChanged {
            name,
            value,
            pane_id,
            ..
        }) = stream.recv_timeout(Duration::from_millis(300))
            && name == "all_panes_watch"
            && value == "pane_two_special"
            && pane_id.as_ref() == Some(pane2.id())
        {
            saw_pane2_event = true;
            break;
        }
    }

    assert!(
        saw_pane2_event,
        "expected all-panes subscription event for split pane"
    );
    conn.close().unwrap();

    return;
}

/// Verifies window-targeted (@*) subscription receives notifications on window rename.
#[test]
fn test_subscription_target_window() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    conn.watch_format(
        "win_sub",
        SubscriptionTarget::Window(&win),
        "#{window_name}",
    )
    .unwrap();

    win.rename("renamed_win_for_sub").unwrap();

    let mut saw_win_event = false;
    for _ in 0..20 {
        if let Ok(Event::SubscriptionChanged {
            name,
            value,
            window_id,
            ..
        }) = stream.recv_timeout(Duration::from_millis(300))
            && name == "win_sub"
            && value == "renamed_win_for_sub"
            && window_id.as_ref() == Some(win.id())
        {
            saw_win_event = true;
            break;
        }
    }

    assert!(saw_win_event, "expected window subscription changed event");
    conn.close().unwrap();

    return;
}

/// Verifies session-targeted subscription receives notification when session is renamed.
#[test]
fn test_subscription_target_session() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    conn.watch_format(
        "sess_sub",
        SubscriptionTarget::Session(&sess),
        "#{session_name}",
    )
    .unwrap();

    sess.rename("sess_renamed_sub").unwrap();

    let mut saw_sess_event = false;
    for _ in 0..20 {
        if let Ok(Event::SubscriptionChanged { name, value, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && name == "sess_sub"
            && value == "sess_renamed_sub"
        {
            saw_sess_event = true;
            break;
        }
    }

    assert!(
        saw_sess_event,
        "expected session subscription changed event"
    );
    conn.close().unwrap();

    return;
}

/// Verifies subscription values keep line breaks and literal percent escapes.
#[test]
fn test_subscription_value_preserves_line_breaks() {
    let server = TmuxTestServer::new().unwrap();
    let pane = server
        .require_session("fixture")
        .unwrap()
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap()
        .active_pane()
        .unwrap();
    let session = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(session.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();
    conn.watch_format("multi_line", SubscriptionTarget::Pane(&pane), "#{@multi}")
        .unwrap();

    let expected = "first\nsecond\r%0A%25";
    pane.options()
        .set_with(
            "@multi",
            SetOptionOptions {
                value: Some(expected.to_string()),
                ..Default::default()
            },
        )
        .unwrap();

    let mut seen = Vec::new();
    for _ in 0..20 {
        match stream.recv_timeout(Duration::from_millis(300)) {
            Ok(Event::SubscriptionChanged { name, value, .. }) if name == "multi_line" => {
                if value == expected {
                    conn.close().unwrap();
                    return;
                }
                seen.push(value);
            }
            Ok(_) | Err(_) => {}
        }
    }
    panic!("no subscription value {expected:?}; saw {seen:?}");
}

fn output_contains(stream: &EventStream, pane: &PaneId, marker: &str, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if let Ok(Event::Output { pane_id, data, .. }) = stream.recv_timeout(remaining)
            && &pane_id == pane
            && String::from_utf8_lossy(&data).contains(marker)
        {
            return true;
        }
    }
    return false;
}

/// Verifies output is off by default and enabling one pane does not enable the others.
#[test]
fn test_subscription_pane_output_control() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let watched = server
        .require_session("fixture")
        .unwrap()
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap()
        .active_pane()
        .unwrap();
    let other = watched
        .split(SplitOptions::default().direction(Direction::Horizontal))
        .unwrap();

    let conn = server
        .open_control(session.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    watched.submit("echo default_$((40+2))").unwrap();
    assert!(!output_contains(
        &stream,
        watched.id(),
        "default_42",
        Duration::from_secs(1)
    ));

    conn.set_pane_output(&watched, true).unwrap();

    other.submit("echo other_$((40+2))").unwrap();

    watched.submit("echo watched_$((40+2))").unwrap();
    assert!(output_contains(
        &stream,
        watched.id(),
        "watched_42",
        Duration::from_secs(5)
    ));

    let late = watched
        .split(SplitOptions::default().direction(Direction::Vertical))
        .unwrap();
    late.submit("echo late_$((40+2))").unwrap();

    other.submit("echo other_again_$((40+2))").unwrap();

    let deadline = Instant::now() + Duration::from_secs(1);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if let Ok(Event::Output { pane_id, .. }) = stream.recv_timeout(remaining) {
            assert_eq!(
                &pane_id,
                watched.id(),
                "output from a pane that was not enabled"
            );
        }
    }

    conn.set_pane_output(&watched, false).unwrap();
    watched.submit("echo off_$((40+2))").unwrap();
    assert!(!output_contains(
        &stream,
        watched.id(),
        "off_42",
        Duration::from_secs(1)
    ));

    conn.close().unwrap();
}

/// Verifies multiple independent event streams on the same control connection both receive events.
#[test]
fn test_subscription_multiple_subscribers() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream1 = conn.events(EventOptions::default()).unwrap();
    let stream2 = conn.events(EventOptions::default()).unwrap();

    sess.rename("broadcast_sess_name").unwrap();

    let mut stream1_saw = false;
    let mut stream2_saw = false;

    for _ in 0..20 {
        if let Ok(Event::SessionRenamed { name, .. }) =
            stream1.recv_timeout(Duration::from_millis(300))
            && name == "broadcast_sess_name"
        {
            stream1_saw = true;
            break;
        }
    }

    for _ in 0..20 {
        if let Ok(Event::SessionRenamed { name, .. }) =
            stream2.recv_timeout(Duration::from_millis(300))
            && name == "broadcast_sess_name"
        {
            stream2_saw = true;
            break;
        }
    }

    assert!(
        stream1_saw,
        "stream 1 did not receive session renamed event"
    );
    assert!(
        stream2_saw,
        "stream 2 did not receive session renamed event"
    );
    conn.close().unwrap();

    return;
}

/// Verifies dropping one event subscriber stream does not break delivery to surviving streams.
#[test]
fn test_subscription_stream_drop_isolation() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream1 = conn.events(EventOptions::default()).unwrap();
    let stream2 = conn.events(EventOptions::default()).unwrap();

    // Drop stream 1
    drop(stream1);

    // Trigger event
    sess.rename("surviving_stream_sess").unwrap();

    let mut stream2_saw = false;
    for _ in 0..20 {
        if let Ok(Event::SessionRenamed { name, .. }) =
            stream2.recv_timeout(Duration::from_millis(300))
            && name == "surviving_stream_sess"
        {
            stream2_saw = true;
            break;
        }
    }

    assert!(
        stream2_saw,
        "stream 2 failed to receive event after stream 1 dropped"
    );
    conn.close().unwrap();

    return;
}

/// Verifies `watch_format` rejects names and format strings containing NUL bytes.
#[test]
fn test_subscription_invalid_format_arguments() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let res1 = conn.watch_format("bad\0name", SubscriptionTarget::AllPanes, "#{pane_title}");
    assert!(matches!(res1, Err(Error::InvalidArgument(_))));

    let res2 = conn.watch_format("good_name", SubscriptionTarget::AllPanes, "bad\0format");
    assert!(matches!(res2, Err(Error::InvalidArgument(_))));

    conn.close().unwrap();

    return;
}

/// Verifies custom `EventOptions` capacity configuration when creating an event stream.
#[test]
fn test_subscription_event_options_custom_capacity() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn
        .events(EventOptions {
            max_count: 64,
            ..Default::default()
        })
        .unwrap();

    sess.rename("custom_cap_sess").unwrap();

    let mut received = false;
    for _ in 0..20 {
        if let Ok(Event::SessionRenamed { name, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && name == "custom_cap_sess"
        {
            received = true;
            break;
        }
    }

    assert!(
        received,
        "expected session renamed event with custom capacity stream"
    );
    conn.close().unwrap();

    return;
}
