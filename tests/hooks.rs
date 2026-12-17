//! Integration tests for tmux hooks and key bindings across scopes.

use rstmux::command::{Command, CommandSequence};
use rstmux::input::Key;
use rstmux::testing::TmuxTestServer;
use rstmux::{BindOptions, BindingsOptions, UnbindOptions};
use std::ffi::OsStr;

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

    let opt_val = server.global_session_options().user("@hook_fired").unwrap();
    assert_eq!(opt_val.effective.as_deref(), Some(OsStr::new("1")));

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
fn test_hook_scope_boundaries_and_global_window_hooks() {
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

    let seq = CommandSequence::new(vec![
        Command::with_args("display-message", &["-p", "hook"]).unwrap(),
    ]);

    assert!(win.hooks().set("after-new-window", &seq).is_err());
    assert!(pane.hooks().set("after-new-window", &seq).is_err());
    assert!(pane.hooks().set("window-renamed", &seq).is_err());

    server.global_hooks().set("pane-died", &seq).unwrap();
    assert!(
        server
            .global_hooks()
            .list()
            .unwrap()
            .iter()
            .any(|entry| return entry.name.starts_with("pane-died["))
    );
    server.global_hooks().unset("pane-died").unwrap();
}

#[test]
fn test_key_bindings() {
    let server = TmuxTestServer::new().unwrap();

    let key = Key::new("C-x").unwrap();
    let cmd = Command::with_args("display-message", &["hello key binding"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Bind key
    server
        .bind(
            "prefix",
            &key,
            &seq,
            BindOptions {
                note: Some("test binding note".into()),
                ..Default::default()
            },
        )
        .unwrap();

    // Unbind key
    server
        .unbind(Some("prefix"), Some(&key), UnbindOptions::default())
        .unwrap();
}

#[test]
fn binding_inspection_updates_notes_and_filters_before_first_match() {
    let server = TmuxTestServer::new().unwrap();
    let first = Key::new("F1").unwrap();
    let noted = Key::new("F2").unwrap();
    let sequence = CommandSequence::new(vec![
        Command::with_args("display-message", &["hello"]).unwrap(),
    ]);
    server
        .bind("test-bindings", &first, &sequence, BindOptions::default())
        .unwrap();
    server
        .bind(
            "test-bindings",
            &noted,
            &sequence,
            BindOptions {
                note: Some("édition".into()),
                repeat: true,
                ..Default::default()
            },
        )
        .unwrap();
    let selection = BindingsOptions {
        table: Some("test-bindings".into()),
        notes_only: true,
        first_match: true,
        ..Default::default()
    };
    let bindings = server.find_bindings(selection.clone()).unwrap();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].key, noted);
    assert!(bindings[0].repeat);
    assert!(bindings[0].parsed());
    assert_eq!(
        bindings[0].payload.commands().unwrap()[0].name(),
        "display-message"
    );
    let notes = server
        .binding_notes(BindingsOptions {
            key: Some(noted.clone()),
            prefix: Some("pré ".into()),
            ..selection
        })
        .unwrap();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].key.contains("pré"));
    assert_eq!(notes[0].note, "édition");
    assert!(notes[0].raw.contains("édition"));
    server
        .bind(
            "test-bindings",
            &noted,
            &CommandSequence::default(),
            BindOptions {
                clear_note: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        server
            .find_bindings(BindingsOptions {
                table: Some("test-bindings".into()),
                notes_only: true,
                ..Default::default()
            })
            .unwrap()
            .is_empty()
    );
    assert!(
        server
            .bindings(Some("nonexistent-table"))
            .unwrap()
            .is_empty()
    );
}
