//! Integration tests for coordination, synchronization channels, sourcing, and shell execution.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use rstmux::command::Command;
use rstmux::config::{Config, Limits};
use rstmux::coordination::{ShellMode, SourceOptions};
use rstmux::testing::TmuxTestServer;
use rstmux::{Error, Server};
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
    server
        .wait_for("test-channel", Instant::now() + Duration::from_secs(2))
        .unwrap();
}

#[test]
fn wait_for_uses_the_caller_deadline_instead_of_command_timeout() {
    let fixture = TmuxTestServer::new().unwrap();
    let waiting = Server::new(
        Config::new()
            .socket(fixture.endpoint().socket.clone().unwrap())
            .limits(Limits {
                command_timeout: Duration::from_millis(30),
                ..Limits::default()
            }),
    )
    .unwrap();
    let notifier = fixture.server().clone();
    let signal = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));

        notifier.signal("caller-bounded").unwrap();
    });

    waiting
        .wait_for("caller-bounded", Instant::now() + Duration::from_secs(2))
        .unwrap();

    signal.join().unwrap();
    assert!(matches!(
        waiting.wait_for(
            "never-signaled",
            Instant::now()
                .checked_sub(Duration::from_millis(1))
                .unwrap()
        ),
        Err(Error::Timeout)
    ));
}

#[test]
fn test_lock_and_unlock() {
    let server = TmuxTestServer::new().unwrap();

    // Acquire lock
    server
        .lock("lock-channel", Instant::now() + Duration::from_secs(2))
        .unwrap();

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

    let val = server
        .global_session_options()
        .user("@sourced_opt")
        .unwrap();
    assert_eq!(val.effective.as_deref(), Some("42"));

    // Test source_text via stdin
    server
        .source_text(
            "set-option -g @dynamic_opt 'hello dynamic'\n",
            SourceOptions::default(),
        )
        .unwrap();

    let val2 = server
        .global_session_options()
        .user("@dynamic_opt")
        .unwrap();
    assert_eq!(val2.effective.as_deref(), Some("hello dynamic"));
}

#[test]
fn test_if_format() {
    let server = TmuxTestServer::new().unwrap();

    let then_cmd = Command::with_args("set-option", &["-g", "@if_result", "then"]).unwrap();
    let else_cmd = Command::with_args("set-option", &["-g", "@if_result", "else"]).unwrap();

    // Condition is true (non-zero / non-empty)
    server.if_format("1", &then_cmd, Some(&else_cmd)).unwrap();
    let val = server.global_session_options().user("@if_result").unwrap();
    assert_eq!(val.effective.as_deref(), Some("then"));

    // Condition is false (0 or empty)
    server.if_format("0", &then_cmd, Some(&else_cmd)).unwrap();
    let val2 = server.global_session_options().user("@if_result").unwrap();
    assert_eq!(val2.effective.as_deref(), Some("else"));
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

#[test]
fn run_shell_preserves_shell_and_tmux_format_syntax() {
    let server = TmuxTestServer::new().unwrap();
    let result = server
        .run_shell(
            "x=/a/b; printf '%s' \"${x##*/} #{session_name}\"",
            ShellMode::Foreground,
        )
        .unwrap();
    assert_eq!(result.stdout, b"b #{session_name}\n");
}
