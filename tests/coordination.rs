//! Integration tests for coordination, synchronization channels, sourcing, and shell execution.

use std::fs;
use std::thread;
use std::time::Duration;

use rstmux::command::Command;
use rstmux::coordination::{ShellMode, SourceOptions};
use rstmux::testing::TmuxTestServer;
use tempfile::NamedTempFile;

#[test]
fn test_wait_for_and_signal() {
    let server = TmuxTestServer::new().unwrap();
    let srv_clone = server.server().clone();

    // Spawn a thread that signals after a short delay
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        srv_clone.signal("test-channel").unwrap();
    });

    // Wait for the channel
    server.wait_for("test-channel").unwrap();
}

#[test]
fn test_lock_and_unlock() {
    let server = TmuxTestServer::new().unwrap();

    // Acquire lock
    server.lock("lock-channel").unwrap();

    // Release lock
    server.unlock("lock-channel").unwrap();
}

#[test]
fn test_source_file_and_source_text() {
    let server = TmuxTestServer::new().unwrap();

    // Test source_file
    let temp = NamedTempFile::new().unwrap();
    fs::write(temp.path(), b"set-option -g @sourced_opt 42\n").unwrap();

    server
        .source_file(temp.path(), SourceOptions::default())
        .unwrap();

    let val = server.global_session_options().user("sourced_opt").unwrap();
    assert_eq!(val.as_deref(), Some("42"));

    // Test source_text via stdin
    server
        .source_text(
            "set-option -g @dynamic_opt 'hello dynamic'\n",
            SourceOptions::default(),
        )
        .unwrap();

    let val2 = server.global_session_options().user("dynamic_opt").unwrap();
    assert_eq!(val2.as_deref(), Some("hello dynamic"));
}

#[test]
fn test_if_format() {
    let server = TmuxTestServer::new().unwrap();

    let then_cmd = Command::with_args("set-option", &["-g", "@if_result", "then"]).unwrap();
    let else_cmd = Command::with_args("set-option", &["-g", "@if_result", "else"]).unwrap();

    // Condition is true (non-zero / non-empty)
    server.if_format("1", &then_cmd, Some(&else_cmd)).unwrap();
    let val = server.global_session_options().user("if_result").unwrap();
    assert_eq!(val.as_deref(), Some("then"));

    // Condition is false (0 or empty)
    server.if_format("0", &then_cmd, Some(&else_cmd)).unwrap();
    let val2 = server.global_session_options().user("if_result").unwrap();
    assert_eq!(val2.as_deref(), Some("else"));
}

#[test]
fn test_run_shell() {
    let server = TmuxTestServer::new().unwrap();

    let res = server
        .run_shell("echo 'shell execution test'", ShellMode::Foreground)
        .unwrap();
    assert_eq!(res.exit_code, Some(0));
    assert!(
        res.stdout_string()
            .unwrap()
            .contains("shell execution test")
    );
}
