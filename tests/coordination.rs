//! Integration tests for coordination, synchronization channels, sourcing, and shell execution.

use std::collections::HashMap;
use std::env;
use std::error::Error as StdError;
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use rstmux::command::{Command, CommandSequence};
use rstmux::config::{Config, Limits};
use rstmux::control::ControlOptions;
use rstmux::coordination::{RunShellOptions, SourceOptions};
use rstmux::create::{NewSessionOptions, Program};
use rstmux::testing::TmuxTestServer;
use rstmux::{ChannelWait, Error, Server};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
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

fn exited(wait: &ChannelWait, timeout: Duration) -> Result<bool, Box<dyn StdError>> {
    let mut fds = [PollFd::new(wait, PollFlags::IN)];
    let timeout = Timespec::try_from(timeout)?;
    return Ok(poll(&mut fds, Some(&timeout))? > 0);
}

#[test]
fn spawned_wait_becomes_readable_only_after_signal() {
    let server = TmuxTestServer::new().unwrap();
    let wait = server.spawn_wait_for("spawned").unwrap();

    assert!(!exited(&wait, Duration::from_millis(200)).unwrap());
    server.signal("spawned").unwrap();
    assert!(exited(&wait, Duration::from_secs(2)).unwrap());
    wait.wait(Instant::now() + Duration::from_secs(2)).unwrap();
}

#[test]
fn spawned_wait_returns_signal_sent_before_it_was_polled() {
    let server = TmuxTestServer::new().unwrap();
    let wait = server.spawn_wait_for("early").unwrap();

    thread::sleep(Duration::from_millis(100));

    server.signal("early").unwrap();

    wait.wait(Instant::now() + Duration::from_secs(2)).unwrap();
}

#[test]
fn spawned_wait_times_out_at_deadline() {
    let server = TmuxTestServer::new().unwrap();
    let wait = server.spawn_wait_for("silent").unwrap();
    let started = Instant::now();

    assert!(matches!(
        wait.wait(started + Duration::from_millis(150)),
        Err(Error::Timeout)
    ));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn cancelled_wait_leaves_later_waiters_working() {
    let server = TmuxTestServer::new().unwrap();
    server.spawn_wait_for("reused").unwrap().cancel().unwrap();
    drop(server.spawn_wait_for("reused").unwrap());

    thread::sleep(Duration::from_millis(100));

    let wait = server.spawn_wait_for("reused").unwrap();
    let notifier = server.server().clone();
    let signal = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));

        notifier.signal("reused").unwrap();
    });
    wait.wait(Instant::now() + Duration::from_secs(2)).unwrap();

    signal.join().unwrap();
}

#[test]
fn spawn_wait_for_rejects_invalid_channel() {
    let server = TmuxTestServer::new().unwrap();

    assert!(matches!(
        server.spawn_wait_for("bad channel"),
        Err(Error::InvalidName { .. })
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
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("42")));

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
    assert_eq!(val2.effective.as_deref(), Some(OsStr::new("hello dynamic")));
}

#[test]
fn test_if_format() {
    let server = TmuxTestServer::new().unwrap();

    let then_cmd = Command::with_args("set-option", &["-g", "@if_result", "then"]).unwrap();
    let else_cmd = Command::with_args("set-option", &["-g", "@if_result", "else"]).unwrap();

    // Condition is true (non-zero / non-empty)
    server.if_format("1", &then_cmd, Some(&else_cmd)).unwrap();
    let val = server.global_session_options().user("@if_result").unwrap();
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("then")));

    // Condition is false (0 or empty)
    server.if_format("0", &then_cmd, Some(&else_cmd)).unwrap();
    let val2 = server.global_session_options().user("@if_result").unwrap();
    assert_eq!(val2.effective.as_deref(), Some(OsStr::new("else")));
}

#[test]
fn test_run_shell() {
    let server = TmuxTestServer::new().unwrap();

    let res = server
        .run_shell("echo 'shell execution test'", RunShellOptions::default())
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
            RunShellOptions::default(),
        )
        .unwrap();
    assert_eq!(result.stdout, b"b #{session_name}\n");
}

#[test]
fn if_shell_runs_literal_shell_command_and_branches() {
    let server = TmuxTestServer::new().unwrap();
    let yes = CommandSequence::new(vec![
        Command::with_args("set-option", &["-g", "@if_shell_opt", "yes"]).unwrap(),
    ]);
    let no = CommandSequence::new(vec![
        Command::with_args("set-option", &["-g", "@if_shell_opt", "no"]).unwrap(),
    ]);

    server
        .if_shell(
            "x=/a/b; [ \"${x##*/}\" = b ] && [ '#{session_name}' = '#{session_name}' ]",
            &yes,
            Some(&no),
        )
        .unwrap();
    assert_eq!(
        server
            .global_session_options()
            .user("@if_shell_opt")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("yes"))
    );

    server.if_shell("false", &yes, Some(&no)).unwrap();
    assert_eq!(
        server
            .global_session_options()
            .user("@if_shell_opt")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("no"))
    );
}

#[test]
fn relative_dir_resolves_to_config_dir() {
    let cache = PathBuf::from(env::var_os("HOME").unwrap()).join(".cache/rstmux-tests");
    fs::create_dir_all(&cache).unwrap();
    let root = tempfile::Builder::new()
        .prefix("rel-")
        .tempdir_in(cache)
        .unwrap();
    let daemon_dir = root.path().join("daemon");
    let client_dir = root.path().join("client");
    let hash_sub = client_dir.join("sub#dir");

    for dir in [
        daemon_dir.join("sub"),
        client_dir.join("sub"),
        hash_sub.clone(),
    ] {
        fs::create_dir_all(dir).unwrap();
    }

    let config_file = root.path().join("tmux.conf");
    fs::write(&config_file, b"").unwrap();

    let sock = root.path().join("s");
    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());

    let mut env_map = HashMap::new();
    for key in ["PATH", "SHELL", "TERM", "LC_ALL"] {
        if let Some(val) = env::var_os(key) {
            env_map.insert(key.into(), val);
        }
    }
    env_map.insert("HOME".into(), root.path().as_os_str().to_owned());

    let daemon_srv = Server::new(
        Config::new()
            .binary(&binary)
            .socket_path(&sock)
            .config_file(&config_file)
            .env(env_map.clone())
            .dir(&daemon_dir),
    )
    .unwrap();
    let sess = daemon_srv
        .new_session(
            NewSessionOptions::default()
                .name("dirs")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let client_srv = Server::new(
        Config::new()
            .binary(&binary)
            .socket_path(&sock)
            .config_file(&config_file)
            .env(env_map)
            .dir(&client_dir),
    )
    .unwrap();

    let want_sub = fs::canonicalize(client_dir.join("sub")).unwrap();
    let want_hash = fs::canonicalize(&hash_sub).unwrap();

    let res = client_srv
        .run_shell(
            "pwd -P",
            RunShellOptions {
                dir: Some(PathBuf::from("sub")),
                include_stderr: true,
                ..RunShellOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        PathBuf::from(res.stdout_string().unwrap().trim()),
        want_sub,
        "RunShell(dir=sub) did not resolve against Config.dir"
    );

    let res_hash = client_srv
        .run_shell(
            "pwd -P",
            RunShellOptions {
                dir: Some(PathBuf::from("sub#dir")),
                include_stderr: true,
                ..RunShellOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        PathBuf::from(res_hash.stdout_string().unwrap().trim()),
        want_hash,
        "RunShell(dir=sub#dir) did not resolve against Config.dir"
    );

    let conn = client_srv
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let created = conn
        .server()
        .new_session(
            NewSessionOptions::default()
                .name("control-rel")
                .dir("sub")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();
    let panes = created.panes().unwrap();
    assert_eq!(panes.len(), 1);
    let got_pane_path = fs::canonicalize(&panes[0].current_path)
        .unwrap_or_else(|_| return panes[0].current_path.clone());
    assert_eq!(
        got_pane_path, want_sub,
        "control new_session(dir=sub) did not resolve against Config.dir"
    );

    conn.close().unwrap();

    daemon_srv
        .run(&Command::new("kill-server").unwrap())
        .unwrap();
}
