//! Integration tests for daemon replacement, stale handle detection, and recovery.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};

use rstmux::config::{Config, Limits, LogLevel, Socket, Utf8Mode};
use rstmux::create::{NewSessionOptions, Program, Size};
use rstmux::error::Error;
use rstmux::server::Server;
use tempfile::TempDir;

#[test]
fn test_daemon_replacement_stale_handle_rejection() {
    let dir = TempDir::new().unwrap();
    let socket_path = dir.path().join("s");
    let config_file = dir.path().join("tmux.conf");
    fs::write(&config_file, b"").unwrap();

    let mut env = HashMap::new();

    if let Ok(p) = env::var("PATH") {
        env.insert("PATH".to_string(), p);
    }
    env.insert("HOME".to_string(), dir.path().display().to_string());
    env.insert("SHELL".to_string(), "/bin/sh".to_string());
    env.insert("TERM".to_string(), "xterm-256color".to_string());
    env.insert("LC_ALL".to_string(), "C.UTF-8".to_string());

    let binary = env::var("TMUX_TEST_BINARY")
        .ok()
        .map_or_else(|| return PathBuf::from("tmux"), PathBuf::from);

    let config_a = Config {
        binary: binary.clone(),
        socket: Some(Socket::Path(socket_path.clone())),
        config_file: Some(config_file.clone()),
        env: Some(env.clone()),
        dir: Some(dir.path().to_path_buf()),
        limits: Limits::default(),
        utf8: Utf8Mode::Default,
        colors_256: false,
        terminal_features: Vec::new(),
        log_level: LogLevel::None,
        login_shell: false,
    };

    // 1. Start Server A and acquire handle to session "fixture"
    let server_a = Server::new(config_a).unwrap();
    let session_a = server_a
        .new_session(
            NewSessionOptions::default()
                .name("fixture")
                .program(Program::exec("/bin/sh"))
                .size(Size {
                    width: 80,
                    height: 24,
                }),
        )
        .unwrap();

    let info_a = server_a.probe().unwrap();
    let pid_a = info_a.identity.pid;

    // 2. Kill Server A process directly via SIGKILL
    let raw_pid = i32::try_from(pid_a).unwrap();
    if let Some(proc_pid) = Pid::from_raw(raw_pid) {
        kill_process(proc_pid, Signal::KILL).unwrap();
    }

    thread::sleep(Duration::from_millis(100));

    // 3. Start Server B on the EXACT same socket path with a new session "replacement"
    let config_b = Config {
        binary,
        socket: Some(Socket::Path(socket_path)),
        config_file: Some(config_file),
        env: Some(env),
        dir: Some(dir.path().to_path_buf()),
        limits: Limits::default(),
        utf8: Utf8Mode::Default,
        colors_256: false,
        terminal_features: Vec::new(),
        log_level: LogLevel::None,
        login_shell: false,
    };

    let server_b = Server::new(config_b).unwrap();
    let _session_b = server_b
        .new_session(
            NewSessionOptions::default()
                .name("replacement")
                .program(Program::exec("/bin/sh"))
                .size(Size {
                    width: 80,
                    height: 24,
                }),
        )
        .unwrap();

    let info_b = server_b.probe().unwrap();
    assert_ne!(
        info_a.identity.pid, info_b.identity.pid,
        "Server B must have a different PID than Server A"
    );

    // 4. Attempting to mutate or operate using Server A's handle MUST fail with ServerChanged!
    let err = session_a.rename("malicious-rename").unwrap_err();
    assert!(
        matches!(err.root_cause(), Error::ServerChanged),
        "expected Error::ServerChanged on stale handle after daemon replacement, got: {err:?}"
    );
    assert_eq!(err.effect(), rstmux::Effect::NotSent);

    // Cleanup Server B
    let pid_b = info_b.identity.pid;
    let raw_pid_b = i32::try_from(pid_b).unwrap();

    if let Some(proc_pid) = Pid::from_raw(raw_pid_b) {
        kill_process(proc_pid, Signal::KILL).unwrap();
    }
}
