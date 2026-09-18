//! Integration tests for control mode (`-C` / `-CC`) streaming and event notifications.

use std::time::Duration;

use rstmux::command::Command;
use rstmux::control::{ControlNewSessionOptions, ControlOptions, Event, EventOptions};
use rstmux::create::{Direction, NewWindowOptions, SplitOptions};
use rstmux::testing::TmuxTestServer;

#[test]
fn test_control_mode_send_command() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();
    assert!(!conn.is_closed());

    // Send a command over the control wire
    let cmd = Command::new("display-message", &["-p", "hello from control"]).unwrap();
    let res = conn.send_command(&cmd).unwrap();
    assert_eq!(res.exit_code, Some(0));
    assert!(res.stdout_string().unwrap().contains("hello from control"));

    conn.close().unwrap();
    assert!(conn.is_closed());
}

#[test]
fn test_control_mode_event_streaming() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // Trigger an event: rename session
    sess.rename("streaming-sess").unwrap();

    // Read event from stream with timeout
    let mut saw_session_renamed = false;
    for _ in 0..10 {
        if let Some(Event::SessionRenamed { name, .. }) = stream
            .next_event_timeout(Duration::from_millis(300))
            .unwrap()
        {
            if name == "streaming-sess" {
                saw_session_renamed = true;
                break;
            }
        }
    }
    assert!(saw_session_renamed, "expected %session-renamed event");

    // Trigger another event: create window
    let link = sess
        .new_window(NewWindowOptions::default().name("event-win"))
        .unwrap();

    let mut saw_window_add = false;
    for _ in 0..10 {
        if let Some(Event::WindowAdd { window_id, .. }) = stream
            .next_event_timeout(Duration::from_millis(300))
            .unwrap()
        {
            if &window_id == link.window_id() {
                saw_window_add = true;
                break;
            }
        }
    }
    assert!(saw_window_add, "expected %window-add event");

    // Trigger another event: split pane causing layout change
    let win = link.window();
    let pane = win.active_pane().unwrap();
    pane.split(SplitOptions::default().direction(Direction::Horizontal))
        .unwrap();

    let mut saw_layout_change = false;
    for _ in 0..10 {
        if let Some(Event::LayoutChange { window_id, .. }) = stream
            .next_event_timeout(Duration::from_millis(300))
            .unwrap()
        {
            if &window_id == win.id() {
                saw_layout_change = true;
                break;
            }
        }
    }
    assert!(saw_layout_change, "expected %layout-change event");

    conn.close().unwrap();
}

#[test]
fn test_control_new_session() {
    let server = TmuxTestServer::new().unwrap();

    let conn = server
        .open_control_new_session(ControlNewSessionOptions {
            name: Some("ctrl-new-sess".to_string()),
            ..Default::default()
        })
        .unwrap();

    assert!(!conn.is_closed());

    let cmd = Command::new("display-message", &["-p", "-F", "#{session_name}"]).unwrap();
    let res = conn.send_command(&cmd).unwrap();
    assert_eq!(res.stdout_string().unwrap().trim(), "ctrl-new-sess");

    conn.close().unwrap();
}
