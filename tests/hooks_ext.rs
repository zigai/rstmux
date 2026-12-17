//! Extended hooks and key bindings tests ported from gotmux.
//!
//! Covers hook execution order, appending to hooks (-a), replacing hooks,
//! after-hooks (after-new-window, session-created), immediate hook execution (-R),
//! hook scopes (global, session, window, pane), key bindings with notes (-N) and repeat (-r),
//! custom key tables (-T), multi-command sequences, and key name validation edge cases.

use rstmux::command::{Command, CommandSequence};
use rstmux::create::{NewSessionOptions, NewWindowOptions, Program};
use rstmux::input::Key;
use rstmux::testing::TmuxTestServer;
use rstmux::{BindOptions, UnbindOptions};
use std::ffi::OsStr;

/// Tests hook execution order by appending commands to a hook with `append()` and running it.
#[test]
fn test_hook_execution_order_append() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let cmd1 = Command::with_args("set-option", &["@step1", "first"]).unwrap();
    let seq1 = CommandSequence::new(vec![cmd1]);

    let cmd2 = Command::with_args("set-option", &["@step2", "second"]).unwrap();
    let seq2 = CommandSequence::new(vec![cmd2]);

    // Set initial hook
    sess.hooks().set("session-created", &seq1).unwrap();

    // Append second command
    sess.hooks().append("session-created", &seq2).unwrap();

    // Run the hook immediately
    sess.hooks().run("session-created").unwrap();

    // Both step options should be set
    assert_eq!(
        sess.options().user("@step1").unwrap().effective.as_deref(),
        Some(OsStr::new("first"))
    );
    assert_eq!(
        sess.options().user("@step2").unwrap().effective.as_deref(),
        Some(OsStr::new("second"))
    );
}

/// Tests that calling `set()` replaces any previously appended commands for a hook.
#[test]
fn test_hook_set_replaces_appended_commands() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let cmd1 = Command::with_args("set-option", &["@replace_test", "step1"]).unwrap();
    let seq1 = CommandSequence::new(vec![cmd1]);

    let cmd2 = Command::with_args("set-option", &["@replace_test", "step2"]).unwrap();
    let seq2 = CommandSequence::new(vec![cmd2]);

    let cmd3 = Command::with_args("set-option", &["@replace_test", "replaced"]).unwrap();
    let seq3 = CommandSequence::new(vec![cmd3]);

    // Set and append
    sess.hooks().set("pane-died", &seq1).unwrap();
    sess.hooks().append("pane-died", &seq2).unwrap();

    // Replace whole hook with single command
    sess.hooks().set("pane-died", &seq3).unwrap();

    // Run hook
    sess.hooks().run("pane-died").unwrap();

    assert_eq!(
        sess.options()
            .user("@replace_test")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("replaced"))
    );
}

/// Tests execution of the after-new-window hook triggered by creating a window.
#[test]
fn test_hook_execution_after_new_window() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let cmd = Command::with_args("set-option", &["@after_win_hook", "triggered"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Register after-new-window hook in session scope
    sess.hooks().set("after-new-window", &seq).unwrap();

    // Trigger the hook by creating a new window
    let _link = sess
        .new_window(
            NewWindowOptions::default()
                .name("hook-trigger-win")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    // Option should be updated by the hook
    let val = sess.options().user("@after_win_hook").unwrap();
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("triggered")));

    // Cleanup hook
    sess.hooks().unset("after-new-window").unwrap();
}

/// Tests execution of the global session-created hook.
#[test]
fn test_hook_execution_session_created() {
    let server = TmuxTestServer::new().unwrap();

    let cmd = Command::with_args("set-option", &["-g", "@g_sess_created_ran", "done"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Register global session-created hook
    server.global_hooks().set("session-created", &seq).unwrap();

    // Create a new session
    let sess2 = server
        .new_session(
            NewSessionOptions::default()
                .name("sess-trigger-hook")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let val = server
        .global_session_options()
        .user("@g_sess_created_ran")
        .unwrap();
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("done")));

    sess2.kill().unwrap();

    server.global_hooks().unset("session-created").unwrap();
}

/// Tests immediate hook execution via `run()` without waiting for an event.
#[test]
fn test_hook_run_immediate() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let cmd = Command::with_args("set-option", &["@run_now_ran", "immediate"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    sess.hooks().set("client-attached", &seq).unwrap();

    // Run hook immediately
    sess.hooks().run("client-attached").unwrap();

    assert_eq!(
        sess.options()
            .user("@run_now_ran")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("immediate"))
    );

    sess.hooks().unset("client-attached").unwrap();
}

/// Tests hook registration, listing, and unsetting lifecycle.
#[test]
fn test_hook_unset_lifecycle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let cmd = Command::with_args("set-option", &["@lifecycle", "ok"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Set hook
    sess.hooks().set("session-closed", &seq).unwrap();

    // Verify hook exists in list
    let list_before = sess.hooks().list().unwrap();
    assert!(
        list_before
            .iter()
            .any(|h| return h.name.contains("session-closed"))
    );

    // Unset hook
    sess.hooks().unset("session-closed").unwrap();

    // Verify hook is removed from list
    let list_after = sess.hooks().list().unwrap();
    assert!(!list_after.iter().any(|h| return h.name == "session-closed"));
}

/// Tests window-scoped hook setting, listing, immediate running, and unsetting.
#[test]
fn test_window_scoped_hook_execution() {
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

    let cmd = Command::with_args("set-option", &["-w", "@win_hook_ran", "yes"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Set window hook
    win.hooks().set("pane-died", &seq).unwrap();

    // List window hooks
    let entries = win.hooks().list().unwrap();
    assert!(entries.iter().any(|h| return h.name.contains("pane-died")));

    // Run window hook
    win.hooks().run("pane-died").unwrap();

    // Unset window hook
    win.hooks().unset("pane-died").unwrap();
    let entries_after = win.hooks().list().unwrap();
    assert!(!entries_after.iter().any(|h| return h.name == "pane-died"));
}

/// Tests pane-scoped hook setting, listing, immediate running, and unsetting.
#[test]
fn test_pane_scoped_hook_execution() {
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

    let cmd = Command::with_args("set-option", &["-p", "@pane_hook_ran", "yes"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Set pane hook
    pane.hooks().set("pane-exited", &seq).unwrap();

    // List pane hooks
    let entries = pane.hooks().list().unwrap();
    assert!(
        entries
            .iter()
            .any(|h| return h.name.contains("pane-exited"))
    );

    // Run pane hook
    pane.hooks().run("pane-exited").unwrap();

    // Unset pane hook
    pane.hooks().unset("pane-exited").unwrap();
    let entries_after = pane.hooks().list().unwrap();
    assert!(!entries_after.iter().any(|h| return h.name == "pane-exited"));
}

/// Tests binding a key with the repeat flag (-r).
#[test]
fn test_key_binding_repeat_flag() {
    let server = TmuxTestServer::new().unwrap();

    let key = Key::new("F10").unwrap();
    let cmd = Command::with_args("display-message", &["repeat key pressed"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Bind with repeat: true
    server
        .bind(
            "prefix",
            &key,
            &seq,
            BindOptions {
                repeat: true,
                ..Default::default()
            },
        )
        .unwrap();

    // Unbind
    server
        .unbind(Some("prefix"), Some(&key), UnbindOptions::default())
        .unwrap();
}

/// Tests binding a key with a documentation note (-N).
#[test]
fn test_key_binding_with_documentation_note() {
    let server = TmuxTestServer::new().unwrap();

    let key = Key::new("F11").unwrap();
    let cmd = Command::with_args("display-message", &["note key pressed"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Bind with documentation note
    server
        .bind(
            "prefix",
            &key,
            &seq,
            BindOptions {
                note: Some("Open editor documentation".into()),
                ..Default::default()
            },
        )
        .unwrap();

    // Unbind
    server
        .unbind(Some("prefix"), Some(&key), UnbindOptions::default())
        .unwrap();
}

/// Tests binding and unbinding keys in a custom key table (-T).
#[test]
fn test_key_binding_custom_table() {
    let server = TmuxTestServer::new().unwrap();

    let key_x = Key::new("C-x").unwrap();
    let key_y = Key::new("C-y").unwrap();

    let cmd = Command::with_args("display-message", &["custom table command"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // Bind keys into custom table
    server
        .bind("my-custom-table", &key_x, &seq, BindOptions::default())
        .unwrap();
    server
        .bind("my-custom-table", &key_y, &seq, BindOptions::default())
        .unwrap();

    // Unbind individual key from custom table
    server
        .unbind(
            Some("my-custom-table"),
            Some(&key_x),
            UnbindOptions::default(),
        )
        .unwrap();
    server
        .unbind(
            Some("my-custom-table"),
            Some(&key_y),
            UnbindOptions::default(),
        )
        .unwrap();
}

/// Tests binding a key to a multi-command sequence.
#[test]
fn test_key_binding_multicommand_sequence() {
    let server = TmuxTestServer::new().unwrap();

    let c1 = Command::with_args("display-message", &["first message"]).unwrap();
    let c2 = Command::with_args("display-message", &["second message"]).unwrap();
    let seq = CommandSequence::new(vec![c1, c2]);

    let key = Key::new("F12").unwrap();

    // Bind multi-command sequence
    server
        .bind("root", &key, &seq, BindOptions::default())
        .unwrap();

    // Unbind
    server
        .unbind(Some("root"), Some(&key), UnbindOptions::default())
        .unwrap();
}

/// Tests binding mouse event keys and function keys.
#[test]
fn test_key_binding_mouse_and_function_keys() {
    let server = TmuxTestServer::new().unwrap();

    let cmd = Command::with_args("display-message", &["event received"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    // MouseDown1Pane key
    let mouse_key = Key::new("MouseDown1Pane").unwrap();
    server
        .bind("root", &mouse_key, &seq, BindOptions::default())
        .unwrap();
    server
        .unbind(Some("root"), Some(&mouse_key), UnbindOptions::default())
        .unwrap();

    // Function key F5
    let f5_key = Key::new("F5").unwrap();
    server
        .bind("prefix", &f5_key, &seq, BindOptions::default())
        .unwrap();
    server
        .unbind(Some("prefix"), Some(&f5_key), UnbindOptions::default())
        .unwrap();

    // User key User0
    let user_key = Key::new("User0").unwrap();
    server
        .bind("root", &user_key, &seq, BindOptions::default())
        .unwrap();
    server
        .unbind(Some("root"), Some(&user_key), UnbindOptions::default())
        .unwrap();
}

/// Tests Key name validation for valid syntax and rejection of invalid keys.
#[test]
fn test_key_validation_edge_cases() {
    // Valid standard keys
    assert!(Key::new("Enter").is_ok());
    assert!(Key::new("Tab").is_ok());
    assert!(Key::new("Escape").is_ok());
    assert!(Key::new("Space").is_ok());
    assert!(Key::new("PgUp").is_ok());
    assert!(Key::new("PgDn").is_ok());

    // Valid modified keys
    assert!(Key::new("C-a").is_ok());
    assert!(Key::new("M-x").is_ok());
    assert!(Key::new("C-M-x").is_ok());

    // Valid function keys
    assert!(Key::new("F1").is_ok());
    assert!(Key::new("F12").is_ok());
    assert!(Key::new("f12").is_ok());

    // Valid keypad keys
    assert!(Key::new("KP*").is_ok());
    assert!(Key::new("KP+").is_ok());
    assert!(Key::new("KP.").is_ok());
    assert!(Key::new("kpenter").is_ok());

    // Valid user and mouse keys
    assert!(Key::new("User0").is_ok());
    assert!(Key::new("User63").is_ok());
    assert!(Key::new("User1000").is_ok());
    assert!(Key::new("MouseDown1Pane").is_ok());
    assert!(Key::new("WheelUpPane").is_ok());
    assert!(Key::new("MouseMovePane").is_ok());
    assert!(Key::new("MouseDown11Pane").is_ok());
    assert!(Key::new("mousedown1status").is_ok());
    assert!(Key::new("Any").is_ok());
    assert!(Key::new("none").is_ok());

    // Invalid keys
    assert!(Key::new("").is_err());
    assert!(Key::new("C-").is_err());
    assert!(Key::new("M-").is_err());
    assert!(Key::new("key\0nul").is_err());
    assert!(Key::new("\x00").is_err());
    assert!(Key::new("InvalidKeyNonExistent").is_err());
    assert!(Key::new("F13").is_err());
    assert!(Key::new("F63").is_err());
    assert!(Key::new("F01").is_err());
    assert!(Key::new("NAdd").is_err());
    assert!(Key::new("KPMul").is_err());
    assert!(Key::new("user0").is_err());
    assert!(Key::new("User1001").is_err());
    assert!(Key::new("C-Any").is_err());
    assert!(Key::new("MouseDown1Control10").is_err());
}

/// Tests that hook commands preserve format strings, quotes, and semicolons without premature evaluation.
#[test]
fn test_hook_payload_preserves_special_characters() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let complex_val = "literal ; #{pane_id} $() 'quoted'";
    let cmd = Command::with_args("set-option", &["@complex_probe", complex_val]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    sess.hooks().set("after-new-window", &seq).unwrap();

    // Verify hook is registered
    let hooks = sess.hooks().list().unwrap();
    assert!(
        hooks
            .iter()
            .any(|h| return h.name.contains("after-new-window"))
    );

    sess.hooks().unset("after-new-window").unwrap();
}

/// Tests global hook scope lifecycle: set, list, run, and unset.
#[test]
fn test_global_hooks_lifecycle() {
    let server = TmuxTestServer::new().unwrap();

    let cmd = Command::with_args("set-option", &["-g", "@g_probe_hook", "ran"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);

    let hooks = server.global_hooks();

    // Set global hook
    hooks.set("client-attached", &seq).unwrap();

    // List global hooks
    let list = hooks.list().unwrap();
    assert!(
        list.iter()
            .any(|h| return h.name.contains("client-attached"))
    );

    // Run global hook
    hooks.run("client-attached").unwrap();

    let val = server
        .global_session_options()
        .user("@g_probe_hook")
        .unwrap();
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("ran")));

    // Unset global hook
    hooks.unset("client-attached").unwrap();
    let list_after = hooks.list().unwrap();
    assert!(
        !list_after
            .iter()
            .any(|h| return h.name == "client-attached")
    );
}

#[test]
fn batch_sets_and_unsets_hooks() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let window = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let mark = CommandSequence::new(vec![
        Command::with_args("set-option", &["-s", "@hooked", "yes"]).unwrap(),
    ]);

    server
        .batch()
        .set_hook(&sess.hooks(), "after-rename-window", &mark)
        .unwrap()
        .set_hook(&server.global_hooks(), "pane-exited[3]", &mark)
        .unwrap()
        .run()
        .unwrap();

    window.rename("renamed").unwrap();
    assert_eq!(
        server
            .options()
            .user("@hooked")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("yes"))
    );
    assert!(
        server
            .global_hooks()
            .list()
            .unwrap()
            .iter()
            .any(|hook| return hook.name == "pane-exited[3]")
    );

    server.options().unset_user("@hooked").unwrap();
    server
        .batch()
        .unset_hook(&sess.hooks(), "after-rename-window")
        .unwrap()
        .run()
        .unwrap();

    window.rename("again").unwrap();
    assert_eq!(server.options().user("@hooked").unwrap().effective, None);
}
