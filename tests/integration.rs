//! Integration tests covering session, window, and pane lifecycles, queries, and capture.

use std::thread;
use std::time::Duration;

use rstmux::create::{
    Direction, NewSessionOptions, NewWindowOptions, Program, Size, SplitOptions, SplitSize,
};
use rstmux::input::{CaptureOptions, Key};
use rstmux::operations::{BreakPaneOptions, JoinOptions};
use rstmux::query::QueryOptions;
use rstmux::testing::TmuxTestServer;

#[test]
fn test_session_lifecycle() {
    let server = TmuxTestServer::new().unwrap();

    // The fixture session already exists
    let sessions = server.sessions().unwrap();
    assert!(!sessions.is_empty());
    assert!(sessions.iter().any(|s| return s.name == "fixture"));

    // Create a new session
    let sess = server
        .new_session(NewSessionOptions::default().name("test-sess").size(Size {
            width: 80,
            height: 24,
        }))
        .unwrap();

    assert_eq!(sess.name().unwrap(), "test-sess");
    assert!(server.has_session("test-sess").unwrap());

    // Rename session
    sess.rename("renamed-sess").unwrap();
    assert_eq!(sess.name().unwrap(), "renamed-sess");
    assert!(server.has_session("renamed-sess").unwrap());
    assert!(!server.has_session("test-sess").unwrap());

    // Find session
    let found = server.require_session("renamed-sess").unwrap();
    assert_eq!(found.id(), sess.id());

    // Kill session
    sess.kill().unwrap();
    assert!(!server.has_session("renamed-sess").unwrap());
}

#[test]
fn test_window_lifecycle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Create new window
    let link = sess
        .new_window(
            NewWindowOptions::default()
                .name("test-win")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let win = link.window().unwrap();
    assert_eq!(win.name().unwrap(), "test-win");

    // Rename window
    win.rename("editor").unwrap();
    assert_eq!(win.name().unwrap(), "editor");

    // List windows in session
    let windows = sess.windows().unwrap();
    assert!(windows.len() >= 2);
    assert!(windows.iter().any(|w| return w.window_name == "editor"));

    // Select window
    link.select().unwrap();

    // Navigate windows
    sess.last_window().unwrap();
    sess.next_window().unwrap();
    sess.previous_window().unwrap();

    // Kill window
    win.kill().unwrap();

    let windows_after = sess.windows().unwrap();
    assert!(
        !windows_after
            .iter()
            .any(|w| return w.window_name == "editor")
    );
}

#[test]
fn test_pane_lifecycle_and_splits() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let windows = sess.windows().unwrap();
    let active_link = windows.iter().find(|w| return w.active).unwrap();
    let win = active_link
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();

    let initial_pane = win.active_pane().unwrap();

    // Split horizontally
    let right_pane = initial_pane
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .size(SplitSize::Percent(50)),
        )
        .unwrap();

    assert_ne!(initial_pane.id(), right_pane.id());

    let panes = win.panes().unwrap();
    assert_eq!(panes.len(), 2);

    // Split vertically
    let bottom_pane = right_pane
        .split(
            SplitOptions::default()
                .direction(Direction::Vertical)
                .size(SplitSize::Cells(10)),
        )
        .unwrap();

    let panes_after_vert = win.panes().unwrap();
    assert_eq!(panes_after_vert.len(), 3);

    // Set pane title
    bottom_pane.set_title("logs-pane").unwrap();

    // Toggle zoom
    bottom_pane.toggle_zoom().unwrap();
    bottom_pane.toggle_zoom().unwrap();

    // Select pane
    initial_pane.select().unwrap();

    // Swap panes
    initial_pane.swap_with(&bottom_pane).unwrap();

    // Kill panes
    bottom_pane.kill().unwrap();

    right_pane.kill().unwrap();

    let final_panes = win.panes().unwrap();
    assert_eq!(final_panes.len(), 1);
}

#[test]
fn test_break_and_join_pane() {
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

    let pane2 = pane
        .split(SplitOptions::default().direction(Direction::Horizontal))
        .unwrap();

    // Break pane into separate window
    let broken_link = pane2
        .break_out(BreakPaneOptions {
            name: Some("broken-win".to_string()),
            ..Default::default()
        })
        .unwrap();

    assert_eq!(broken_link.window().unwrap().name().unwrap(), "broken-win");

    // Join it back
    let broken_pane = broken_link.window().unwrap().active_pane().unwrap();
    broken_pane
        .join(
            &pane,
            JoinOptions {
                direction: Direction::Vertical,
                ..Default::default()
            },
        )
        .unwrap();

    assert_eq!(win.panes().unwrap().len(), 2);
}

#[test]
fn test_send_keys_and_capture() {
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

    // Send text and enter
    pane.send_text("echo 'hello rstmux'").unwrap();
    pane.send_keys(&[Key::new("Enter").unwrap()]).unwrap();

    // Sleep briefly so shell can execute
    thread::sleep(Duration::from_millis(150));

    // Capture pane output
    let captured = pane.capture_string(CaptureOptions::default()).unwrap();
    assert!(
        captured.contains("hello rstmux"),
        "expected 'hello rstmux' in output, got: {captured}"
    );

    // Submit convenience helper
    pane.submit("echo 'submitted command'").unwrap();

    thread::sleep(Duration::from_millis(150));

    let captured2 = pane.capture_string(CaptureOptions::default()).unwrap();
    assert!(captured2.contains("submitted command"));
}

#[test]
fn test_format_evaluation() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let res = server
        .format(Some(sess.id().as_str()), "#{session_name}")
        .unwrap();
    assert_eq!(res, b"fixture");

    let multi = server
        .format_multi(
            Some(sess.id().as_str()),
            &["#{session_name}", "#{session_windows}"],
        )
        .unwrap();
    assert_eq!(multi.len(), 2);
    assert_eq!(multi.first().unwrap(), b"fixture");
}

#[test]
fn test_query_filtering() {
    let server = TmuxTestServer::new().unwrap();
    let _s2 = server
        .new_session(NewSessionOptions::default().name("filter-test"))
        .unwrap();

    let filtered = server
        .sessions_with(&QueryOptions {
            filter: Some("#{==:#{session_name},filter-test}".to_string()),
            ..Default::default()
        })
        .unwrap();

    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered.first().unwrap().name, "filter-test");
}
