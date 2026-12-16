//! Integration tests for control mode fault recovery, connection drops, and error resilience.

use std::fs::{self, Permissions};
use std::io::{self, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::resume_unwind;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use rstmux::command::Command;
use rstmux::control::{
    ControlConnection, ControlFailureKind, ControlNewSessionOptions, ControlOptions, Event,
    EventOptions, EventStream, RecvError, RecvTimeoutError,
};
use rstmux::create::NewSessionOptions;
use rstmux::error::Error;
use rstmux::testing::TmuxTestServer;
use rstmux::{Config, CreatedObject, Effect, ObjectKind, Server};

fn assert_event_stream_disconnected(stream: &EventStream) {
    let deadline = Instant::now() + Duration::from_secs(3);
    let error = loop {
        match stream.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(_) => assert!(Instant::now() < deadline, "event stream never disconnected"),
            Err(error) => break error,
        }
    };
    assert_eq!(
        error,
        RecvTimeoutError::Disconnected,
        "closed connection left event stream open"
    );
    assert_eq!(stream.recv(), Err(RecvError::Disconnected));
    assert!(stream.iter().next().is_none());
    assert!(stream.clone().into_iter().next().is_none());
}

#[test]
fn new_session_failure_preserves_confirmed_creation() {
    let directory = tempfile::tempdir().unwrap();
    let binary = directory.path().join("tmux-control");
    fs::write(
        &binary,
        "#!/bin/sh\nIFS= read -r line\nprintf '%s\\n' '%begin 1 1 0' 'TRST1:1:3:$42,' '%end 1 1 0' '%begin 1 2 0' 'bootstrap rejected' '%error 1 2 0'\n",
    )
    .unwrap();
    fs::set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
    let server = Server::new(Config::new().binary(&binary)).unwrap();

    let error = server
        .open_control_new_session(ControlNewSessionOptions::default())
        .unwrap_err();

    assert_eq!(error.effect(), Effect::Confirmed);
    assert_eq!(
        error.created_objects(),
        &[CreatedObject {
            kind: ObjectKind::Session,
            raw_id: "$42".to_string(),
        }]
    );
    assert!(matches!(error.root_cause(), Error::CommandFailed));

    let error = server
        .open_control_new_session(ControlNewSessionOptions {
            attach_if_exists: true,
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(error.effect(), Effect::Unknown);
    assert!(error.created_objects().is_empty());
}

#[test]
fn new_session_decode_failure_preserves_confirmed_creation() {
    let directory = tempfile::tempdir().unwrap();
    let binary = directory.path().join("tmux-control");
    fs::write(
        &binary,
        r#"#!/bin/sh
IFS= read -r bootstrap
IFS= read -r completion
IFS= read -r acknowledgment
marker=${completion#*TRST-STARTUP-}
marker=${marker%%[^0123456789abcdef]*}
marker=TRST-STARTUP-$marker
printf '%s\n' '%begin 1 1 0' 'TRST1:1:3:$42,' '%end 1 1 0' \
    '%begin 1 2 0' 'TRST1:1:1:x,' '%end 1 2 0' \
    '%begin 1 3 0' "$marker" '%end 1 3 0' \
    '%begin 1 4 0' "$marker-ACK" '%end 1 4 0'
"#,
    )
    .unwrap();
    fs::set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
    let server = Server::new(Config::new().binary(&binary)).unwrap();

    let error = server
        .open_control_new_session(ControlNewSessionOptions::default())
        .unwrap_err();

    assert_eq!(error.effect(), Effect::Confirmed);
    assert_eq!(
        error.created_objects(),
        &[CreatedObject {
            kind: ObjectKind::Session,
            raw_id: "$42".to_string(),
        }]
    );
    assert!(matches!(error.root_cause(), Error::Protocol(_)));
}

/// Closing disconnects all subscriptions while connection handles remain alive.
#[test]
fn test_control_fault_close_disconnects_event_streams() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(session.id(), ControlOptions::default())
        .unwrap();
    let conn_clone = conn.clone();
    let stream = conn.events(EventOptions::default()).unwrap();
    let other_stream = conn.events(EventOptions::default()).unwrap();

    conn.close().unwrap();

    assert_event_stream_disconnected(&stream);
    assert_event_stream_disconnected(&other_stream);
    assert!(conn.is_closed());
    assert!(conn_clone.is_closed());
}

#[test]
fn test_control_fault_last_connection_drop_cleans_up_client() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(session.id(), ControlOptions::default())
        .unwrap();
    let remaining = conn.clone();
    let stream = conn.events(EventOptions::default()).unwrap();
    drop(conn);

    let command = Command::with_args("display-message", &["-p", "still connected"]).unwrap();
    assert_eq!(
        remaining
            .send_command(&command)
            .unwrap()
            .stdout_str()
            .unwrap(),
        "still connected\n"
    );
    drop(remaining);

    assert_event_stream_disconnected(&stream);

    let deadline = Instant::now() + Duration::from_secs(3);

    while server
        .clients()
        .unwrap()
        .iter()
        .any(|client| return client.control)
    {
        assert!(
            Instant::now() < deadline,
            "last connection drop left a control client attached"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// Verifies invalid command over control wire returns `CommandFailed` with stderr and leaves wire usable.
#[test]
fn test_control_fault_command_failure() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    // 1. Dispatch an invalid command
    let bogus_cmd = Command::new("nonexistent-bogus-command-12345").unwrap();
    let res = conn.send_command(&bogus_cmd);

    let error = res.unwrap_err();
    assert!(matches!(error.root_cause(), Error::CommandFailed));
    let result = error.command_result().unwrap();
    assert_eq!(result.exit_code, Some(1));
    let stderr = result.stderr_str().unwrap();
    assert!(
        stderr.contains("unknown command") || stderr.contains("nonexistent"),
        "unexpected stderr: {stderr}"
    );

    // 2. Subsequent valid command must succeed normally
    let valid_cmd = Command::with_args("display-message", &["-p", "fault_recovery_ok"]).unwrap();
    let ok_res = conn.send_command(&valid_cmd).unwrap();
    assert_eq!(ok_res.stdout_string().unwrap().trim(), "fault_recovery_ok");

    conn.close().unwrap();

    return;
}

/// Verifies concurrent commands on one control connection are pipelined and each caller
/// receives its own response.
#[test]
fn test_control_fault_concurrent_commands_are_pipelined() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = Arc::new(
        server
            .open_control(sess.id(), ControlOptions::default())
            .unwrap(),
    );

    let handles: Vec<_> = (0..8)
        .map(|i| {
            let conn = Arc::clone(&conn);
            return thread::spawn(move || {
                let mut outputs = Vec::new();

                for j in 0..10 {
                    let text = format!("msg_{i}_{j}");
                    let cmd = Command::with_args("display-message", &["-p", &text]).unwrap();
                    let result = conn.send_command(&cmd).unwrap();
                    outputs.push((text, result.stdout_string().unwrap()));
                }

                return outputs;
            });
        })
        .collect();

    for handle in handles {
        for (expected, actual) in handle.join().unwrap() {
            assert_eq!(actual, format!("{expected}\n"));
        }
    }

    conn.close().unwrap();
}

/// Verifies unsolicited session destruction causes tmux to emit %exit and closes connection.
#[test]
fn test_control_fault_unsolicited_exit_on_kill_session() {
    let server = TmuxTestServer::new().unwrap();
    let doomed = server
        .new_session(NewSessionOptions::default().name("doomed_exit_sess"))
        .unwrap();

    let conn = server
        .open_control(doomed.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // Kill session from server handle
    doomed.kill().unwrap();

    // Await exit notification or connection closure
    let mut saw_exit = false;
    let deadline = Instant::now() + Duration::from_secs(3);

    while Instant::now() < deadline {
        if conn.is_closed() {
            saw_exit = true;
            break;
        }
        if let Ok(Event::Exit { .. }) = stream.recv_timeout(Duration::from_millis(100)) {
            saw_exit = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert!(saw_exit, "connection failed to notice unsolicited exit");
    assert_event_stream_disconnected(&stream);

    let cmd = Command::with_args("display-message", &["-p", "should_fail"]).unwrap();
    let error = conn.send_command(&cmd).unwrap_err();
    assert!(matches!(
        error.control_failure().map(|failure| return failure.kind()),
        Some(rstmux::ControlFailureKind::SessionExited { .. })
    ));

    return;
}

/// Verifies sending commands on a closed control connection immediately returns `Error::Closed`.
#[test]
fn test_control_fault_closed_connection_rejects_commands() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    conn.close().unwrap();
    assert!(conn.is_closed());

    let cmd = Command::with_args("display-message", &["-p", "test_closed"]).unwrap();
    let error = conn.send_command(&cmd).unwrap_err();
    assert!(matches!(
        error.control_failure().map(|failure| return failure.kind()),
        Some(rstmux::ControlFailureKind::Closed)
    ));

    return;
}

/// Verifies subscribing to events on a closed control connection returns `Error::Closed`.
#[test]
fn test_control_fault_closed_connection_rejects_events() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    conn.close().unwrap();
    assert!(conn.is_closed());

    let error = conn.events(EventOptions::default()).unwrap_err();
    assert!(matches!(
        error.control_failure().map(|failure| return failure.kind()),
        Some(rstmux::ControlFailureKind::Closed)
    ));

    return;
}

/// Verifies calling `close()` multiple times on a control connection is idempotent.
#[test]
fn test_control_fault_idempotent_close() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    for _ in 0..5 {
        assert!(conn.close().is_ok());
        assert!(conn.is_closed());
    }

    return;
}

/// Verifies killing the child process of a control connection marks connection as closed.
#[test]
fn test_control_fault_kill_child_process() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // Obtain child PID
    let clients = server.clients().unwrap();
    let client_pid = clients.iter().find_map(|c| {
        if c.control {
            return c.pid;
        }
        return None;
    });

    assert!(client_pid.is_some(), "control client PID not found");
    let raw_pid = i32::try_from(client_pid.unwrap()).unwrap_or(0);

    // Terminate the client process via SIGKILL
    if let Some(pid) = Pid::from_raw(raw_pid) {
        kill_process(pid, Signal::KILL).unwrap();
    }

    // Await reader loop EOF detection and connection transition to closed
    let mut closed = false;
    let deadline = Instant::now() + Duration::from_secs(3);

    while Instant::now() < deadline {
        if conn.is_closed() {
            closed = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert!(
        closed,
        "connection failed to mark itself closed after child was killed"
    );
    assert_event_stream_disconnected(&stream);

    let cmd = Command::with_args("display-message", &["-p", "test_dead_proc"]).unwrap();
    let error = conn.send_command(&cmd).unwrap_err();
    assert!(matches!(
        error.control_failure().map(|failure| return failure.kind()),
        Some(rstmux::ControlFailureKind::ProcessExited {
            signal: Some(9),
            ..
        })
    ));

    return;
}

/// Verifies tmux server daemon remains intact and functional after control client abruptly dies.
#[test]
fn test_control_fault_server_survives_control_client_death() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let _conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    // Terminate the control connection abruptly
    let clients = server.clients().unwrap();
    for c in clients {
        if c.control
            && let Some(pid) = c.pid
        {
            let raw_pid = i32::try_from(pid).unwrap_or(0);
            if let Some(p) = Pid::from_raw(raw_pid) {
                kill_process(p, Signal::KILL).unwrap();
            }
        }
    }

    thread::sleep(Duration::from_millis(150));

    // Verify tmux daemon is healthy and can create new sessions and connections
    assert!(server.has_session("fixture").unwrap());

    let new_sess = server
        .new_session(NewSessionOptions::default().name("post_fault_survivor"))
        .unwrap();
    assert_eq!(new_sess.name().unwrap(), "post_fault_survivor");

    let conn2 = server
        .open_control(new_sess.id(), ControlOptions::default())
        .unwrap();
    assert!(!conn2.is_closed());

    let cmd = Command::with_args("display-message", &["-p", "server_alive"]).unwrap();
    let res = conn2.send_command(&cmd).unwrap();
    assert_eq!(res.stdout_string().unwrap().trim(), "server_alive");

    conn2.close().unwrap();

    return;
}

/// Verifies `recv_timeout` returns `Err(RecvTimeoutError::Timeout)` on an idle connection without error.
#[test]
fn test_control_fault_event_stream_timeout_on_idle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // tmux may still be delivering the attach-time %session-changed notification.
    let mut start = Instant::now();

    let mut ev = stream.recv_timeout(Duration::from_millis(100));

    while matches!(ev, Ok(Event::SessionChanged { .. })) {
        start = Instant::now();
        ev = stream.recv_timeout(Duration::from_millis(100));
    }

    let elapsed = start.elapsed();

    assert_eq!(ev, Err(RecvTimeoutError::Timeout));
    assert!(elapsed >= Duration::from_millis(80));

    conn.close().unwrap();

    return;
}

/// Verifies issuing detach-client over the control wire gracefully exits the client.
#[test]
fn test_control_fault_detach_client_exit() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    // Detach client over wire
    let cmd = Command::new("detach-client").unwrap();
    // Detach may close the control wire before its reply; the closure is checked below.
    drop(conn.send_command(&cmd));

    // Await connection closed
    let mut closed = false;
    let deadline = Instant::now() + Duration::from_secs(3);

    while Instant::now() < deadline {
        if conn.is_closed() {
            closed = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert!(closed, "connection failed to close after detach-client");

    return;
}

/// Verifies `Command::new` with empty name returns `InvalidArgument` error before dispatch.
#[test]
fn test_control_fault_invalid_command_empty() {
    let res = Command::new("");
    assert!(matches!(res, Err(Error::InvalidArgument(_))));
    return;
}

/// A control peer whose replies are released explicitly by the test. The side
/// socket reports receipt of a complete request, independently of its response.
struct GatedControlPeer {
    connection: ControlConnection,
    received: BufReader<UnixStream>,
    release: UnixStream,
    _directory: tempfile::TempDir,
}

impl GatedControlPeer {
    fn new(options: ControlOptions) -> rstmux::Result<Self> {
        fs::create_dir_all(".cache").map_err(Error::Io)?;

        let directory = tempfile::Builder::new()
            .prefix("control-queue-")
            .tempdir_in(".cache")
            .map_err(Error::Io)?;
        let directory_path = fs::canonicalize(directory.path()).map_err(Error::Io)?;
        let listener = UnixListener::bind(directory_path.join("peer.sock")).map_err(Error::Io)?;
        let binary = directory_path.join("tmux-control");
        fs::write(
            &binary,
            r#"#!/usr/bin/env python3
import os
import pathlib
import re
import shlex
import socket
import sys

directory = pathlib.Path(__file__).parent
peer = socket.socket(socket.AF_UNIX)
peer.settimeout(3)
peer.connect(str(directory / "peer.sock"))
gate = peer.makefile("rwb", buffering=0)
sequence = 0

def block(data, flags):
    global sequence
    sequence += 1
    header = f"1 {sequence} {flags}".encode()
    sys.stdout.buffer.write(b"%begin " + header + b"\n" + data + b"\n%end " + header + b"\n")
    sys.stdout.buffer.flush()

def record(fields):
    return b"TRST1:" + str(len(fields)).encode() + b":" + b"".join(
        str(len(field)).encode() + b":" + field + b"," for field in fields
    )

bootstrap = sys.stdin.buffer.readline()
completion = sys.stdin.buffer.readline()
acknowledgment = sys.stdin.buffer.readline()
marker = re.search(rb"TRST-STARTUP-[0-9a-f]+", completion).group()
fields = [
    b"123", b"1", os.fsencode(directory / "tmux.sock"), b"3.7", b"4096",
    b"control-test", b"", str(os.getpid()).encode(), b"1", b"1",
    b"80", b"24", b"$1", b"1", b"0", b"no-output",
]
block(record(fields), 0)
block(marker, 0)
block(marker + b"-ACK", 0)

while True:
    command = sys.stdin.buffer.readline()
    if not command:
        break
    completion = sys.stdin.buffer.readline()
    acknowledgment = sys.stdin.buffer.readline()
    marker = re.search(rb"TRST-COMPLETE-[0-9a-f]+-[0-9]+", completion).group()
    label = shlex.split(command.decode())[2].encode()
    gate.write(label + b"\n")
    reply = gate.readline()
    if not reply:
        break
    block(reply.rstrip(b"\n"), 1)
    block(marker, 1)
    block(marker + b"-ACK", 1)
"#,
        )
        .map_err(Error::Io)?;
        fs::set_permissions(&binary, Permissions::from_mode(0o700)).map_err(Error::Io)?;
        let server = Server::new(
            Config::new()
                .binary(binary)
                .socket_path(directory_path.join("tmux.sock"))
                .limits(rstmux::Limits {
                    command_timeout: Duration::from_millis(500),
                    ..Default::default()
                }),
        )?;
        let connection = server.open_control(&rstmux::SessionId::new("$1")?, options)?;
        // The peer connects before emitting startup, so accept cannot wait on
        // request scheduling after open_control has returned.
        let (release, _) = listener.accept().map_err(Error::Io)?;
        release
            .set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(Error::Io)?;

        return Ok(Self {
            connection,
            received: BufReader::new(release.try_clone().map_err(Error::Io)?),
            release,
            _directory: directory,
        });
    }

    fn received(&mut self, expected: &str) -> rstmux::Result<()> {
        use std::io::BufRead as _;
        let mut line = String::new();
        self.received.read_line(&mut line).map_err(Error::Io)?;
        if line != format!("{expected}\n") {
            return Err(Error::Io(io::Error::other(format!(
                "expected request {expected:?}, received {line:?}"
            ))));
        }
        return Ok(());
    }

    fn reply(&mut self, value: &str) -> rstmux::Result<()> {
        use std::io::Write as _;
        writeln!(self.release, "{value}").map_err(Error::Io)?;
        return Ok(());
    }

    fn send(
        &self,
        label: &str,
        padding: usize,
    ) -> rstmux::Result<thread::JoinHandle<rstmux::Result<rstmux::CommandResult>>> {
        let connection = self.connection.clone();
        let command = Command::with_args("display-message", &["-p", label, &"x".repeat(padding)])?;
        return Ok(thread::spawn(move || {
            return connection.send_command(&command);
        }));
    }
}

impl Drop for GatedControlPeer {
    fn drop(&mut self) {
        // Also reap the scripted client when an assertion unwinds.
        // Drop is the terminal cleanup boundary and must not panic during unwind.
        if let Err(error) = self.connection.close() {
            use std::io::Write as _;
            // Stderr can be unavailable during teardown; cleanup was already attempted.
            drop(writeln!(
                io::stderr(),
                "failed to close gated control peer: {error}"
            ));
        }
    }
}

#[test]
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failure; Result propagates fixture and adapter errors"
)]
fn indivisible_control_request_over_byte_quota_is_not_dispatched() -> rstmux::Result<()> {
    let mut peer = GatedControlPeer::new(ControlOptions {
        queued_bytes: 512,
        ..Default::default()
    })?;
    let oversized = peer.send("oversized", 1024)?.join().unwrap().unwrap_err();
    assert!(matches!(oversized.root_cause(), Error::ResourceLimit(_)));
    assert_eq!(oversized.effect(), Effect::NotSent);

    let next = peer.send("after-rejection", 0)?;
    // If the rejected command was sent, this reports "oversized" instead.
    peer.received("after-rejection")?;
    peer.reply("accepted")?;
    assert_eq!(next.join().unwrap().unwrap().stdout, b"accepted\n");
    peer.connection.close().unwrap();
    peer.connection.wait().unwrap();
    return Ok(());
}

fn admission_timeout_preserves_sent_request(
    options: ControlOptions,
    padding: usize,
) -> rstmux::Result<()> {
    let mut peer = GatedControlPeer::new(options)?;
    let first = peer.send("first", padding)?;
    peer.received("first")?;

    let sent = match first.join() {
        Ok(Err(error)) => error,
        Ok(Ok(reply)) => {
            return Err(Error::Protocol(format!(
                "expected sent request timeout, got {reply:?}"
            )));
        }
        Err(payload) => resume_unwind(payload),
    };
    if !matches!(sent.root_cause(), Error::Timeout) || sent.effect() != Effect::Unknown {
        return Err(Error::Protocol(format!(
            "expected sent timeout with unknown effect, got {sent:?}"
        )));
    }

    // A sent timeout retains its slot and bytes until its completion drains.
    // This second request has its own full deadline but must never reach stdin.
    let blocked = peer.send("expired-before-dispatch", padding)?;
    let not_sent = match blocked.join() {
        Ok(Err(error)) => error,
        Ok(Ok(reply)) => {
            return Err(Error::Protocol(format!(
                "expected admission timeout, got {reply:?}"
            )));
        }
        Err(payload) => resume_unwind(payload),
    };
    if !matches!(not_sent.root_cause(), Error::Timeout) || not_sent.effect() != Effect::NotSent {
        return Err(Error::Protocol(format!(
            "expected unsent admission timeout, got {not_sent:?}"
        )));
    }

    peer.reply("late-first-reply")?;
    let after = peer.send("after-drain", padding)?;
    peer.received("after-drain")?;
    peer.reply("fresh-reply")?;
    let reply = match after.join() {
        Ok(result) => result?,
        Err(payload) => resume_unwind(payload),
    };
    if reply.stdout != b"fresh-reply\n" {
        return Err(Error::Protocol(format!(
            "expected fresh reply, got {:?}",
            reply.stdout
        )));
    }
    peer.connection.close()?;
    peer.connection.wait()?;
    return Ok(());
}

#[test]
fn one_slot_admission_times_out_unsent_and_recovers_after_late_reply() -> rstmux::Result<()> {
    return admission_timeout_preserves_sent_request(
        ControlOptions {
            queue_depth: 1,
            ..Default::default()
        },
        0,
    );
}

#[test]
fn byte_quota_admission_times_out_unsent_and_recovers_after_late_reply() -> rstmux::Result<()> {
    // Each request fits individually, but two 600-byte payloads cannot fit in
    // 1024 bytes even without their command and completion framing.
    return admission_timeout_preserves_sent_request(
        ControlOptions {
            queue_depth: 2,
            queued_bytes: 1024,
            ..Default::default()
        },
        600,
    );
}

#[test]
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failure; Result propagates fixture and adapter errors"
)]
fn close_wakes_blocked_control_admission_without_dispatch() -> rstmux::Result<()> {
    let mut peer = GatedControlPeer::new(ControlOptions {
        queue_depth: 1,
        ..Default::default()
    })?;
    let first = peer.send("first", 0)?;
    peer.received("first")?;

    let sent = first.join().unwrap().unwrap_err();
    assert!(matches!(sent.root_cause(), Error::Timeout));
    assert_eq!(sent.effect(), Effect::Unknown);

    let connection = peer.connection.clone();
    let (started_tx, started_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let blocked = thread::spawn(move || {
        let command = Command::with_args("display-message", &["-p", "blocked"]).unwrap();

        started_tx.send(()).unwrap();

        result_tx.send(connection.send_command(&command)).unwrap();
    });
    started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert!(matches!(
        result_rx.recv_timeout(Duration::from_millis(50)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));

    peer.connection.close().unwrap();

    let error = result_rx
        .recv_timeout(Duration::from_secs(1))
        .unwrap()
        .unwrap_err();

    blocked.join().unwrap();
    assert_eq!(error.effect(), Effect::NotSent);
    assert!(matches!(
        error.control_failure().unwrap().kind(),
        ControlFailureKind::Closed
    ));
    peer.connection.wait().unwrap();
    // Closing kills the peer without releasing its first response. No blocked
    // request may have been written behind that first request.
    use std::io::Read as _;
    let mut remaining = String::new();
    peer.received
        .read_to_string(&mut remaining)
        .map_err(Error::Io)?;
    assert_eq!(remaining, "");
    return Ok(());
}

#[test]
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failure; Result propagates fixture and adapter errors"
)]
fn late_control_reply_cannot_complete_a_subsequent_caller() -> rstmux::Result<()> {
    let mut peer = GatedControlPeer::new(ControlOptions {
        queue_depth: 2,
        ..Default::default()
    })?;
    let first = peer.send("timed-out", 0)?;
    peer.received("timed-out")?;

    let error = first.join().unwrap().unwrap_err();
    assert!(matches!(error.root_cause(), Error::Timeout));
    assert_eq!(error.effect(), Effect::Unknown);

    let second = peer.send("second", 0)?;
    peer.reply("stale-first-output")?;
    peer.received("second")?;
    peer.reply("second-output")?;
    assert_eq!(second.join().unwrap().unwrap().stdout, b"second-output\n");
    assert!(!peer.connection.is_closed());
    peer.connection.close().unwrap();
    peer.connection.wait().unwrap();
    return Ok(());
}
