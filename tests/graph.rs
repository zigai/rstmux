//! Integration tests for multi-session window linking graph invariants.

use rstmux::create::{NewSessionOptions, NewWindowOptions};
use rstmux::testing::TmuxTestServer;

#[test]
fn test_graph_shared_window_link_and_unlink() {
    let server = TmuxTestServer::new().unwrap();

    // 1. Session A (fixture) has its initial window
    let sess_a = server.require_session("fixture").unwrap();
    let _win_a = sess_a
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();

    // Create a new window in Session A
    let link_a = sess_a
        .new_window(NewWindowOptions::default().name("shared-win"))
        .unwrap();
    let shared_win = link_a.window().unwrap();

    // 2. Create Session B
    let sess_b = server
        .new_session(NewSessionOptions::default().name("session-b"))
        .unwrap();

    // Link shared_win into Session B at explicit slot 5
    let link_b = shared_win.link(sess_b.id(), Some(5), false).unwrap();
    assert_eq!(link_b.index(), 5);
    assert_eq!(link_b.session_id(), sess_b.id());
    assert_eq!(link_b.window_id(), shared_win.id());

    let links = shared_win.links().unwrap();
    let panes = server.server().panes_in_window(shared_win.id()).unwrap();
    assert!(!panes.is_empty());
    assert!(
        panes
            .iter()
            .all(|pane| return pane.window_id == *shared_win.id())
    );
    assert!(
        links
            .iter()
            .any(|link| return link.session_id == *sess_a.id())
    );
    assert!(
        links
            .iter()
            .any(|link| return link.session_id == *sess_b.id())
    );
    let scoped = sess_a
        .panes_with(&rstmux::QueryOptions {
            filter: Some("#{==:#{window_name},shared-win}".to_string()),
            extra_fields: vec!["session_windows".to_string()],
        })
        .unwrap();
    assert!(!scoped.is_empty());
    assert!(
        scoped
            .iter()
            .all(|pane| return pane.session_id.as_ref() == Some(sess_a.id()))
    );
    assert!(
        scoped
            .iter()
            .all(|pane| return pane.raw.contains_key("session_windows"))
    );

    // Both sessions now link to the same window
    let windows_b = sess_b.windows().unwrap();
    assert!(
        windows_b
            .iter()
            .any(|w| return w.index == 5 && w.window_id == *shared_win.id())
    );

    let windows_a = sess_a.windows().unwrap();
    assert!(
        windows_a
            .iter()
            .any(|w| return w.window_id == *shared_win.id())
    );

    // 3. Unlink from Session B only
    link_b.unlink(false).unwrap();
    assert!(
        shared_win
            .links()
            .unwrap()
            .iter()
            .all(|link| return link.session_id != *sess_b.id())
    );

    // Session B no longer has slot 5
    let windows_b_after = sess_b.windows().unwrap();
    assert!(!windows_b_after.iter().any(|w| return w.index == 5));

    // Session A STILL has shared_win! Unlinking in Session B did NOT kill the shared window!
    let windows_a_after = sess_a.windows().unwrap();
    assert!(
        windows_a_after
            .iter()
            .any(|w| return w.window_id == *shared_win.id())
    );

    // 4. Killing the shared window terminates it across all sessions
    shared_win.kill().unwrap();
    let windows_a_final = sess_a.windows().unwrap();
    assert!(
        !windows_a_final
            .iter()
            .any(|w| return w.window_id == *shared_win.id())
    );
}

#[test]
fn test_graph_swap_and_move_window_links() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let link1 = sess
        .new_window(NewWindowOptions::default().name("win-1"))
        .unwrap();
    let link2 = sess
        .new_window(NewWindowOptions::default().name("win-2"))
        .unwrap();

    let win1_id = link1.window_id().clone();
    let win2_id = link2.window_id().clone();

    // Swap links
    link1.swap_with(&link2).unwrap();

    // Verify slots swapped
    let windows = sess.windows().unwrap();
    let slot1 = windows
        .iter()
        .find(|w| return w.index == link1.index())
        .unwrap();
    let slot2 = windows
        .iter()
        .find(|w| return w.index == link2.index())
        .unwrap();

    assert_eq!(slot1.window_id, win2_id);
    assert_eq!(slot2.window_id, win1_id);
}
