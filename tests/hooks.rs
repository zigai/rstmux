//! Integration tests for tmux hooks and key bindings across scopes.

use rstmux::command::{Command, CommandSequence};
use rstmux::input::Key;
use rstmux::testing::TmuxTestServer;

#[test]
fn test_global_hooks() {
    let server = TmuxTestServer::new().unwrap();
    let hooks = server.global_hooks();

    let cmd1 = Command::with_args("set-option", &["-g", "@hook_fired", "1"]).unwrap();
    let seq = CommandSequence::new(vec![cmd1]);

    // Set hook
    hooks.set("session-created", &seq).unwrap();

    // List hooks
    let entries = hooks.list().unwrap();
    assert!(
        entries
            .iter()
            .any(|h| return h.name.contains("session-created"))
    );

    // Run hook immediately
    hooks.run("session-created").unwrap();

    let opt_val = server.global_session_options().user("hook_fired").unwrap();
    assert_eq!(opt_val.as_deref(), Some("1"));

    // Unset hook
    hooks.unset("session-created").unwrap();
    let entries_after = hooks.list().unwrap();
    assert!(
        !entries_after
            .iter()
            .any(|h| return h.name == "session-created")
    );
}

#[test]
fn test_session_and_window_hooks() {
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

    let cmd = Command::with_args("set-option", &["@sess_hook", "ok"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Session hook
    sess.hooks().set("pane-died", &seq).unwrap();
    sess.hooks().unset("pane-died").unwrap();

    // Window hook
    win.hooks().set("pane-died", &seq).unwrap();
    win.hooks().unset("pane-died").unwrap();
}

#[test]
fn test_key_bindings() {
    let server = TmuxTestServer::new().unwrap();

    let key = Key::new("C-x").unwrap();
    let cmd = Command::with_args("display-message", &["hello key binding"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Bind key
    server
        .bind(&key, &seq, Some("prefix"), false, Some("test binding note"))
        .unwrap();

    // Unbind key
    server.unbind(&key, Some("prefix")).unwrap();
}
