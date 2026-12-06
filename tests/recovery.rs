//! Integration tests for daemon replacement, stale handle detection, and recovery.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};

use rstmux::config::{Config, Limits, LogLevel, Socket, Utf8Mode};
use rstmux::create::{NewSessionOptions, Program, Size};
use rstmux::error::Error;
use rstmux::server::Server;
use rstmux::testing::TmuxTestServer;
use rstmux::{ObjectKind, QueryOptions, ReadRequest, RecordQuery};
use tempfile::TempDir;

#[test]
fn test_daemon_replacement_stale_handle_rejection() {
    let dir = TempDir::new().unwrap();
    let socket_path = dir.path().join("s");
    let config_file = dir.path().join("tmux.conf");
    fs::write(&config_file, b"").unwrap();

    let mut env = HashMap::new();

    if let Some(p) = env::var_os("PATH") {
        env.insert("PATH".into(), p);
    }
    env.insert("HOME".into(), dir.path().as_os_str().to_owned());
    env.insert("SHELL".into(), "/bin/sh".into());
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("LC_ALL".into(), "C.UTF-8".into());

    let binary =
        env::var_os("TMUX_TEST_BINARY").map_or_else(|| return PathBuf::from("tmux"), PathBuf::from);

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

#[test]
fn guarded_read_chunks_reject_daemon_replacement() {
    let fixture = TmuxTestServer::new().unwrap();
    let original = fixture.probe().unwrap().identity;
    let socket = fixture.endpoint().socket_path();
    let cache = PathBuf::from(env::var_os("HOME").unwrap()).join(".cache");
    fs::create_dir_all(&cache).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("rstmux-read-replacement-")
        .tempdir_in(cache)
        .unwrap();
    let script = dir.path().join("tmux");
    let first_chunk = dir.path().join("first-chunk");
    let replaced = dir.path().join("replaced");

    fs::write(
        &script,
        r#"#!/bin/sh
set -eu
if [ ! -e "$RSTMUX_FIRST_CHUNK" ]; then
    "$RSTMUX_REAL_TMUX" "$@" > "$RSTMUX_FIRST_CHUNK"
    cat "$RSTMUX_FIRST_CHUNK"
    exit 0
fi
if [ ! -e "$RSTMUX_REPLACED" ]; then
    fixture_env=$("$RSTMUX_REAL_TMUX" -S "$RSTMUX_SOCKET" show-environment -g TMUX_FIXTURE_ID)
    TMUX_FIXTURE_ID=${fixture_env#TMUX_FIXTURE_ID=}
    export TMUX_FIXTURE_ID
    "$RSTMUX_REAL_TMUX" -S "$RSTMUX_SOCKET" kill-server
    "$RSTMUX_REAL_TMUX" -S "$RSTMUX_SOCKET" -f /dev/null new-session -d -s replacement /bin/sh
    printf 'replacement\n' > "$RSTMUX_REPLACED"
fi
exec "$RSTMUX_REAL_TMUX" "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();

    let mut child_env = HashMap::new();

    if let Some(path) = env::var_os("PATH") {
        child_env.insert("PATH".into(), path);
    }
    child_env.insert("HOME".into(), dir.path().as_os_str().to_owned());
    child_env.insert("SHELL".into(), "/bin/sh".into());
    child_env.insert("TERM".into(), "xterm-256color".into());
    child_env.insert("LC_ALL".into(), "C.UTF-8".into());
    child_env.insert(
        "RSTMUX_REAL_TMUX".into(),
        env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into()),
    );
    child_env.insert("RSTMUX_SOCKET".into(), socket.as_os_str().to_owned());
    child_env.insert(
        "RSTMUX_FIRST_CHUNK".into(),
        first_chunk.as_os_str().to_owned(),
    );
    child_env.insert("RSTMUX_REPLACED".into(), replaced.as_os_str().to_owned());
    let server = Server::new(Config {
        binary: script,
        socket: Some(Socket::Path(socket)),
        config_file: Some(PathBuf::from("/dev/null")),
        env: Some(child_env),
        ..Config::default()
    })
    .unwrap();
    // These projections exceed one guarded chunk. The wrapper completes the
    // first reply before replacing the daemon at the next client invocation.
    let projection = RecordQuery {
        kind: ObjectKind::Session,
        fields: [
            "session_id",
            "session_name",
            "session_created",
            "session_activity",
            "session_path",
            "session_windows",
            "session_attached",
            "session_group",
            "session_width",
            "session_height",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        filter: None,
    };
    let result = server.read(ReadRequest {
        records: vec![projection; 50],
        ..ReadRequest::default()
    });

    assert_eq!(
        fs::read(&replaced).unwrap(),
        b"replacement\n",
        "the read must reach a second chunk after the first reply completes"
    );
    let first_reply = fs::read(first_chunk).unwrap();
    assert!(
        first_reply
            .windows(b"fixture".len())
            .any(|bytes| return bytes == b"fixture"),
        "the completed first chunk must contain the original daemon's session"
    );
    let error = result.unwrap_err();
    assert!(
        matches!(error.root_cause(), Error::ServerChanged),
        "read must reject daemon replacement instead of returning mixed records: {error:?}"
    );
    assert_eq!(error.effect(), rstmux::Effect::NotSent);

    // The rejection is specifically an incarnation change, not loss of the
    // socket: the replacement remains live with different observable data.
    let replacement = fixture
        .read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            ..ReadRequest::default()
        })
        .unwrap();
    assert_ne!(replacement.server.identity, original);
    assert_eq!(
        replacement
            .sessions
            .unwrap()
            .into_iter()
            .map(|session| return session.name)
            .collect::<Vec<_>>(),
        vec!["replacement"]
    );
}
