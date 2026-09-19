//! Integration tests for scoped configuration options across all scopes.

use rstmux::options::{ArrayUpdate, ListOptionOptions};
use rstmux::testing::TmuxTestServer;

#[test]
fn test_server_options() {
    let server = TmuxTestServer::new().unwrap();
    let opts = server.options();

    // escape-time
    opts.set_escape_time(250).unwrap();
    assert_eq!(opts.escape_time().unwrap(), Some(250));

    // buffer-limit
    opts.set_buffer_limit(50).unwrap();
    assert_eq!(opts.buffer_limit().unwrap(), Some(50));

    // exit-empty
    opts.set_exit_empty(false).unwrap();
    assert_eq!(opts.exit_empty().unwrap(), Some(false));
}

#[test]
fn test_session_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    // mouse
    opts.set_mouse(true).unwrap();
    assert_eq!(opts.mouse().unwrap(), Some(true));

    opts.set_mouse(false).unwrap();
    assert_eq!(opts.mouse().unwrap(), Some(false));

    // history-limit
    opts.set_history_limit(5000).unwrap();
    assert_eq!(opts.history_limit().unwrap(), Some(5000));

    // titles
    opts.set_titles(true).unwrap();
    assert_eq!(opts.titles().unwrap(), Some(true));
}

#[test]
fn test_window_options() {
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
    let opts = win.options();

    // aggressive-resize
    opts.set_aggressive_resize(true).unwrap();
    assert_eq!(opts.aggressive_resize().unwrap(), Some(true));

    // automatic-rename
    opts.set_automatic_rename(false).unwrap();
    assert_eq!(opts.automatic_rename().unwrap(), Some(false));

    // synchronize-panes
    opts.set_synchronize_panes(true).unwrap();
    assert_eq!(opts.synchronize_panes().unwrap(), Some(true));
}

#[test]
fn test_pane_options() {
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
    let opts = pane.options();

    // allow-rename
    opts.set_allow_rename(false).unwrap();
    assert_eq!(opts.allow_rename().unwrap(), Some(false));

    // alternate-screen
    opts.set_alternate_screen(true).unwrap();
    assert_eq!(opts.alternate_screen().unwrap(), Some(true));
}

#[test]
fn test_user_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    // Set custom @my-user-opt
    opts.set_user("my-user-opt", "custom-value").unwrap();
    assert_eq!(
        opts.user("my-user-opt").unwrap().as_deref(),
        Some("custom-value")
    );
}

#[test]
fn test_array_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    // Update terminal-features or command-alias array
    opts.update_array(
        "command-alias",
        &[ArrayUpdate {
            index: 100,
            value: Some("myalias=split-window -h".to_string()),
        }],
    )
    .unwrap();

    let arr = opts.array("command-alias").unwrap();
    assert!(
        arr.iter()
            .any(|e| return e.index == 100 && e.value.contains("myalias"))
    );
}

#[test]
fn test_list_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    opts.set_mouse(true).unwrap();
    let entries = opts.list(ListOptionOptions::default()).unwrap();
    assert!(!entries.is_empty());
    assert!(entries.iter().any(|e| return e.name == "mouse"));

    let inherited_entries = opts
        .list(ListOptionOptions {
            inherited: true,
            ..Default::default()
        })
        .unwrap();
    assert!(
        inherited_entries
            .iter()
            .any(|e| return e.name == "base-index")
    );
}
