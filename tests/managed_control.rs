//! Managed control attachment, routing and lifetime recovery.

use rustix::process::{Pid, Signal, kill_process};
use std::error::Error as StdError;
use std::ffi::OsStr;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use rstmux::control::ControlFailureKind;
use rstmux::create::NewSessionOptions;
use rstmux::testing::TmuxTestServer;
use rstmux::{
    CaptureOptions, Command, EnvironmentReadRequest, EnvironmentReadTarget, Error,
    ListEnvironmentOptions, ManagedControlOptions, OptionReadRequest, OptionReadTarget,
    QueryOptions, ReadRequest, SessionId, Transport,
};

fn sessions() -> ReadRequest {
    return ReadRequest {
        sessions: Some(QueryOptions::default()),
        ..Default::default()
    };
}

#[test]
fn concurrent_first_reads_share_one_control_client() {
    let fixture = TmuxTestServer::new().unwrap();
    let manager = fixture.managed_control(Default::default()).unwrap();
    assert_eq!(
        manager.subprocess_server().unwrap().transport(),
        Transport::Subprocess
    );
    let barrier = Arc::new(Barrier::new(5));
    thread::scope(|scope| {
        let mut threads = Vec::new();

        for _ in 0..4 {
            let manager = manager.clone();
            let barrier = Arc::clone(&barrier);
            threads.push(scope.spawn(move || {
                barrier.wait();
                return manager.read(sessions()).unwrap().sessions.unwrap()[0]
                    .id
                    .clone();
            }));
        }

        barrier.wait();
        for worker in threads {
            assert_eq!(
                worker.join().unwrap(),
                *fixture.require_session("fixture").unwrap().id()
            );
        }
    });
    assert_eq!(fixture.clients().unwrap().len(), 1);
    assert_eq!(manager.server().unwrap().transport(), Transport::Control);
    manager.close().unwrap();
    assert!(manager.server().is_err());
}

#[test]
fn missing_preferred_session_falls_back_to_live_session() {
    let fixture = TmuxTestServer::new().unwrap();
    let manager = fixture
        .managed_control(ManagedControlOptions {
            preferred_session: Some(SessionId::new("$999999").unwrap()),
            ..Default::default()
        })
        .unwrap();
    let result = manager.read(sessions()).unwrap();
    assert_eq!(result.sessions.unwrap()[0].name, "fixture");
    manager.close().unwrap();
}

#[test]
fn raw_reads_do_not_attach_and_capture_uses_subprocess() {
    let fixture = TmuxTestServer::new().unwrap();
    fixture
        .global_session_options()
        .set_user("@managed", "value")
        .unwrap();
    fixture
        .global_environment()
        .set("MANAGED_TEST", "present")
        .unwrap();
    let manager = fixture.managed_control(Default::default()).unwrap();
    let raw = manager
        .read(ReadRequest {
            global_session_options: vec!["@managed".to_string()],
            environments: vec![EnvironmentReadRequest {
                target: EnvironmentReadTarget::Global,
                options: ListEnvironmentOptions::default(),
            }],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        raw.global_session_options["@managed"].as_deref(),
        Some(OsStr::new("value"))
    );
    assert!(
        raw.environments[0]
            .iter()
            .any(|entry| return entry.name == "MANAGED_TEST"
                && entry.value.value.as_deref() == Some("present"))
    );
    assert!(fixture.clients().unwrap().is_empty());

    let typed = manager.server().unwrap();
    let pane = typed.panes().unwrap().remove(0).handle(typed).unwrap();
    pane.set_title("managed capture").unwrap();
    let captured = manager
        .capture_panes(&[pane], CaptureOptions::default())
        .unwrap();
    assert_eq!(captured[0].result.title, "managed capture");
    assert!(captured[0].error.is_none());
    manager.close().unwrap();
}

#[test]
fn session_exit_reconnects_reads_but_rejects_old_generation_targets() {
    let fixture = TmuxTestServer::new().unwrap();
    let original = fixture.require_session("fixture").unwrap();
    let replacement = fixture
        .new_session(NewSessionOptions::default().name("replacement"))
        .unwrap();
    let manager = fixture
        .managed_control(ManagedControlOptions {
            preferred_session: Some(original.id().clone()),
            ..Default::default()
        })
        .unwrap();
    let connection = manager.connection().unwrap();
    let old_server = connection.server();
    let old_session = old_server
        .sessions()
        .unwrap()
        .into_iter()
        .find(|info| return info.id == *original.id())
        .unwrap()
        .handle(old_server.clone())
        .unwrap();
    original.kill().unwrap();

    let terminated = connection.wait().unwrap_err();
    assert!(matches!(
        terminated.control_failure().unwrap().kind(),
        ControlFailureKind::SessionExited { .. }
    ));
    let error = manager
        .read(ReadRequest {
            options: vec![OptionReadRequest {
                target: OptionReadTarget::Session(old_session.clone()),
                name: "status".to_string(),
            }],
            environments: vec![EnvironmentReadRequest {
                target: EnvironmentReadTarget::Session(old_session),
                options: ListEnvironmentOptions::default(),
            }],
            ..Default::default()
        })
        .unwrap_err();
    assert!(matches!(
        error.control_failure().unwrap().kind(),
        ControlFailureKind::SessionExited { .. }
    ));
    let result = manager.read(sessions()).unwrap();
    assert_eq!(result.sessions.unwrap()[0].id, *replacement.id());
    assert!(old_server.sessions().is_err());
    manager.close().unwrap();
}

#[test]
fn live_sessionless_daemon_uses_subprocess_for_reads() {
    let fixture = TmuxTestServer::new().unwrap();
    fixture
        .run(&Command::with_args("set-option", &["-s", "exit-empty", "off"]).unwrap())
        .unwrap();
    fixture.require_session("fixture").unwrap().kill().unwrap();
    let manager = fixture.managed_control(Default::default()).unwrap();
    let result = manager
        .read(ReadRequest {
            buffers: true,
            ..Default::default()
        })
        .unwrap();
    assert!(result.buffers.unwrap().is_empty());
    assert!(manager.connection().unwrap_err().is_not_found());
    manager.close().unwrap();
}

#[test]
fn killed_client_failure_is_not_replayed() {
    let fixture = TmuxTestServer::new().unwrap();
    let manager = fixture.managed_control(Default::default()).unwrap();
    let connection = manager.connection().unwrap();
    let pid = connection.client_info().unwrap().pid.unwrap();
    kill_process(
        Pid::from_raw(i32::try_from(pid).unwrap()).unwrap(),
        Signal::KILL,
    )
    .unwrap();

    let failure = connection.wait().unwrap_err();
    assert!(matches!(
        failure.control_failure().unwrap().kind(),
        ControlFailureKind::ProcessExited {
            signal: Some(_),
            ..
        }
    ));
    let error = manager.read(sessions()).unwrap_err();
    assert!(matches!(
        error.control_failure().unwrap().kind(),
        ControlFailureKind::ProcessExited {
            signal: Some(_),
            ..
        }
    ));
    assert!(fixture.clients().unwrap().is_empty());

    if let Err(error) = manager.close() {
        assert!(
            matches!(
                error.control_failure().map(|failure| return failure.kind()),
                Some(ControlFailureKind::ProcessExited {
                    signal: Some(_),
                    ..
                })
            ),
            "unexpected cleanup failure: {error:?}"
        );
    }
}

#[test]
fn absent_daemon_is_not_mistaken_for_sessionless() {
    let fixture = TmuxTestServer::new().unwrap();
    fixture.run(&Command::new("kill-server").unwrap()).unwrap();
    let manager = fixture.managed_control(Default::default()).unwrap();
    assert!(matches!(
        manager.read(sessions()).unwrap_err().root_cause(),
        Error::NoServer
    ));
    manager.close().unwrap();
}

#[test]
fn close_interrupts_an_inflight_attach() {
    let fixture = TmuxTestServer::new().unwrap();
    let socket = fixture.endpoint().socket_path();
    let directory = socket.parent().unwrap();
    let wrapper = directory.join("control-wrapper");
    let ready = directory.join("control-ready");

    fs::write(&wrapper, b"#!/bin/sh\nfor arg do\n  if [ \"$arg\" = -C ]; then\n    : > \"${0%/*}/control-ready\"\n    exec sleep 30\n  fi\ndone\nexec \"${TMUX_TEST_BINARY:-tmux}\" \"$@\"\n").unwrap();
    fs::set_permissions(&wrapper, Permissions::from_mode(0o700)).unwrap();
    let server =
        rstmux::Server::new(rstmux::Config::new().binary(&wrapper).socket_path(socket)).unwrap();
    let manager = server.managed_control(Default::default()).unwrap();
    thread::scope(|scope| {
        let worker = scope.spawn(|| return manager.connection());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() {
            assert!(Instant::now() < deadline, "control client did not start");
            thread::yield_now();
        }

        manager.close().unwrap();
        assert!(worker.join().unwrap().is_err());
    });
    assert!(matches!(
        manager.server().unwrap_err().root_cause(),
        Error::Closed
    ));
    assert!(fixture.clients().unwrap().is_empty());
}

// The peer reports each dispatched read before faulting or releasing its reply.
// Its startup records use the same public control framing as a real client.
const FAULT_PEER: &str = r#"#!/usr/bin/env python3
import os
import pathlib
import re
import sys
import time

root = pathlib.Path(__file__).parent
mode = (root / "mode").read_text()
sequence = 0
def block(data, flags):
    global sequence
    sequence += 1
    header = f"1 {sequence} {flags}".encode()
    sys.stdout.buffer.write(b"%begin " + header + b"\n" + data + b"\n%end " + header + b"\n")
    sys.stdout.buffer.flush()
def record(fields):
    return b"TRST1:" + str(len(fields)).encode() + b":" + b"".join(
        str(len(field)).encode() + b":" + field + b"," for field in fields)

bootstrap = sys.stdin.buffer.readline()
completion = sys.stdin.buffer.readline()
acknowledgment = sys.stdin.buffer.readline()
startup_bytes = sum(len(os.fsencode(arg)) for arg in sys.argv) + len(bootstrap) + len(completion) + len(acknowledgment)
marker = re.search(rb"TRST-STARTUP-[0-9a-f]+", completion).group()
fields = [b"123", b"1", os.fsencode(root / "tmux.sock"), b"3.7", b"4096",
          b"control-test", b"", str(os.getpid()).encode(), b"1", b"1",
          b"80", b"24", b"$1", b"1", b"0", b"no-output"]
if mode == "budget":
    time.sleep(0.30)
block(record(fields), 0)
block(marker, 0)
block(marker + b"-ACK", 0)
while True:
    command = sys.stdin.buffer.readline()
    if not command:
        break
    completion = sys.stdin.buffer.readline()
    acknowledgment = sys.stdin.buffer.readline()
    request_bytes = len(command) + len(completion) + len(acknowledgment)
    (root / "sizes").write_text(f"{startup_bytes} {request_bytes}")
    with (root / "requests").open("ab") as requests:
        requests.write(b"request\n")
    if mode == "protocol":
        sys.stdout.buffer.write(b"%begin 1 77 1\n%end 1 78 1\n")
        sys.stdout.buffer.flush()
        break
    if mode == "timeout":
        time.sleep(3)
        break
    if mode == "budget":
        time.sleep(0.30)
    marker = re.search(rb"TRST-COMPLETE-[0-9a-f]+-[0-9]+", completion).group()
    block(b"rstmux-guard-ok\nTRST1:0:", 1)
    block(marker, 1)
    block(marker + b"-ACK", 1)
"#;

struct FaultPeer {
    directory: tempfile::TempDir,
    manager: rstmux::ManagedControl,
}

impl FaultPeer {
    fn new(mode: &str) -> Result<Self, Box<dyn StdError>> {
        fs::create_dir_all(".cache")?;

        let directory = tempfile::Builder::new()
            .prefix("managed-peer-")
            .tempdir_in(".cache")?;
        let root = fs::canonicalize(directory.path())?;
        let binary = root.join("tmux-control");
        fs::write(&binary, FAULT_PEER)?;
        fs::set_permissions(&binary, Permissions::from_mode(0o700))?;

        fs::write(root.join("mode"), mode)?;
        let config = rstmux::Config::new()
            .binary(binary)
            .socket_path(root.join("tmux.sock"))
            .limits(rstmux::Limits {
                command_timeout: Duration::from_millis(500),
                ..Default::default()
            });
        let server = rstmux::Server::new(config)?;
        let manager = server.managed_control(ManagedControlOptions {
            preferred_session: Some(SessionId::new("$1")?),
            ..Default::default()
        })?;
        return Ok(Self { directory, manager });
    }

    fn requests(&self) -> io::Result<Vec<u8>> {
        return fs::read(self.directory.path().join("requests"));
    }
}

impl Drop for FaultPeer {
    fn drop(&mut self) {
        // Drop is the terminal reporting boundary, including assertion unwinds.
        // Closing a deliberately faulted peer may return its original failure.
        if let Err(error) = self.manager.close() {
            println!("fault peer cleanup returned: {error:?}");
        }
    }
}

#[test]
fn malformed_control_reply_is_not_replayed() {
    let peer = FaultPeer::new("protocol").unwrap();
    let error = peer.manager.read(sessions()).unwrap_err();
    assert!(matches!(
        error.control_failure().unwrap().kind(),
        ControlFailureKind::Protocol
    ));
    assert_eq!(peer.requests().unwrap(), b"request\n");
}

#[test]
fn timed_out_control_read_is_not_replayed() {
    let peer = FaultPeer::new("timeout").unwrap();
    let error = peer.manager.read(sessions()).unwrap_err();
    assert!(matches!(error.root_cause(), Error::Timeout));
    assert_eq!(peer.requests().unwrap(), b"request\n");
}

#[test]
fn lazy_attach_and_read_share_the_original_deadline() {
    let connected = FaultPeer::new("budget").unwrap();
    connected.manager.connection().unwrap();
    assert!(
        connected
            .manager
            .read(sessions())
            .unwrap()
            .sessions
            .unwrap()
            .is_empty()
    );
    assert_eq!(connected.requests().unwrap(), b"request\n");

    let lazy = FaultPeer::new("budget").unwrap();
    let error = lazy.manager.read(sessions()).unwrap_err();
    assert!(matches!(error.root_cause(), Error::Timeout));
    assert_eq!(lazy.requests().unwrap(), b"request\n");
}

#[test]
fn lazy_attach_and_read_share_the_original_input_allowance() {
    let peer = FaultPeer::new("measure").unwrap();
    assert!(
        peer.manager
            .read(sessions())
            .unwrap()
            .sessions
            .unwrap()
            .is_empty()
    );
    peer.manager.close().unwrap();
    let root = fs::canonicalize(peer.directory.path()).unwrap();
    let sizes = fs::read_to_string(root.join("sizes")).unwrap();
    let mut sizes = sizes
        .split_whitespace()
        .map(|value| return value.parse::<usize>().unwrap());
    let startup = sizes.next().unwrap();
    let request = sizes.next().unwrap();
    assert!(startup.min(request) > 16);
    let config = rstmux::Config::new()
        .binary(root.join("tmux-control"))
        .socket_path(root.join("tmux.sock"))
        .limits(rstmux::Limits {
            input_bytes: startup.max(request) + 16,
            ..Default::default()
        });
    let manager = rstmux::Server::new(config)
        .unwrap()
        .managed_control(ManagedControlOptions {
            preferred_session: Some(SessionId::new("$1").unwrap()),
            ..Default::default()
        })
        .unwrap();
    let error = manager.read(sessions()).unwrap_err();
    assert!(matches!(error.root_cause(), Error::InputLimit));
    assert_eq!(peer.requests().unwrap(), b"request\n");
    manager.close().unwrap();
}
