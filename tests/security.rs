//! Security and injection hardening integration tests.
//!
//! Verifies that format expressions, shell metacharacters, command substitutions,
//! and path traversals cannot hijack command execution or escape literal bounds.

use rstmux::buffers::BufferRef;
use rstmux::config::Config;
use rstmux::create::{NewSessionOptions, NewWindowOptions};
use rstmux::testing::TmuxTestServer;
use std::ffi::OsStr;
use tempfile::TempDir;

#[test]
fn test_security_format_injection_in_names() {
    let server = TmuxTestServer::new().unwrap();

    // 1. Session name with format string "#{pane_id}"
    let sess_name = "test-#{pane_id}-literal";
    let session = server
        .new_session(NewSessionOptions::default().name(sess_name))
        .unwrap();

    let name = session.name().unwrap();
    assert_eq!(
        name, sess_name,
        "session name must remain literal and NOT expand format variables"
    );

    // 2. Window name with command injection attempt "#{run-shell:touch ...}"
    let temp = TempDir::new().unwrap();
    let marker_file = temp.path().join("evil_marker");
    let win_name = format!("win-#{{run-shell:touch {}}}", marker_file.display());

    let link = session
        .new_window(NewWindowOptions::default().name(&win_name))
        .unwrap();

    let observed_win_name = link.window().unwrap().name().unwrap();
    assert_eq!(
        observed_win_name, win_name,
        "window name must remain literal"
    );

    assert!(
        !marker_file.exists(),
        "command injection in window name must NOT execute"
    );
}

#[test]
fn window_names_that_tmux_normalizes_are_rejected() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let window = session
        .new_window(NewWindowOptions::default().name("valid"))
        .unwrap()
        .window()
        .unwrap();
    let pane = window.active_pane().unwrap();

    for name in ["back\\slash", "with\ttab", "with\nnewline", "with\u{7f}del"] {
        assert!(
            server
                .new_session(NewSessionOptions::default().window(name))
                .is_err(),
            "new session accepted {name:?}"
        );
        assert!(
            session
                .new_window(NewWindowOptions::default().name(name))
                .is_err(),
            "new window accepted {name:?}"
        );
        assert!(
            server
                .server()
                .open_control_new_session(rstmux::ControlNewSessionOptions {
                    window: Some(name.to_string()),
                    ..Default::default()
                })
                .is_err(),
            "control session accepted {name:?}"
        );
        assert!(window.rename(name).is_err(), "rename accepted {name:?}");
        assert!(
            pane.break_out(rstmux::BreakPaneOptions {
                name: Some(name.to_string()),
                ..Default::default()
            })
            .is_err(),
            "break pane accepted {name:?}"
        );
    }
}

#[test]
fn test_security_user_option_command_injection() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    let temp = TempDir::new().unwrap();
    let marker_file = temp.path().join("option_evil_marker");
    let evil_payload = format!("#{{run-shell:touch {}}}", marker_file.display());

    // Setting user option
    opts.set_user("@evil_opt", &evil_payload).unwrap();

    // Reading it back must yield the literal string
    let retrieved = opts.user("@evil_opt").unwrap();
    assert_eq!(
        retrieved.effective.as_deref(),
        Some(OsStr::new(evil_payload.as_str())),
        "user option must preserve literal text"
    );

    assert!(
        !marker_file.exists(),
        "user option must NOT trigger command execution on set or get"
    );
}

#[test]
fn test_security_buffer_injection_and_binary() {
    let server = TmuxTestServer::new().unwrap();

    let buf_name = "buf-#{pane_id}-inject";
    let buf_ref = BufferRef::name(buf_name).unwrap();

    let binary_payload = b"test\0payload-#{run-shell:echo evil}-with-newlines\n\x01\x02";
    server.write_buffer(binary_payload, Some(buf_name)).unwrap();

    let read_back = server.read_buffer(Some(&buf_ref)).unwrap();
    assert_eq!(
        read_back, binary_payload,
        "buffer content must be preserved verbatim without format evaluation"
    );

    let bufs = server.buffers().unwrap();
    assert!(
        bufs.iter().any(|b| return b.name == buf_name),
        "buffer name must remain literal"
    );

    server.delete_buffer(Some(&buf_ref)).unwrap();
}

#[test]
fn test_security_socket_path_traversal_rejection() {
    // Slashes and relative path traversal in named sockets must be rejected
    assert!(
        Config::new()
            .socket_name("../evil_socket")
            .validate()
            .is_err()
    );
    assert!(Config::new().socket_name("foo/bar").validate().is_err());
    assert!(Config::new().socket_name(".").validate().is_err());
    assert!(Config::new().socket_name("..").validate().is_err());
    assert!(Config::new().socket_name("foo\0bar").validate().is_err());
}
