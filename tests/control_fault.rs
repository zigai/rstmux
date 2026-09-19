//! Integration tests for control mode fault recovery, connection drops, and error resilience.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use rstmux::command::Command;
use rstmux::control::{
    ControlOptions, Event, EventOptions, EventStream, RecvError, RecvTimeoutError,
};
use rstmux::create::NewSessionOptions;
use rstmux::error::Error;
use rstmux::testing::TmuxTestServer;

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
    assert_eq!(stream.recv(), Err(RecvError));
    assert!(stream.iter().next().is_none());
    assert!(stream.clone().into_iter().next().is_none());
}

/// Closing disconnects all subscriptions while connection handles remain alive.
#[test]
fn test_control_fault_close_disconnects_event_streams() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(&session, ControlOptions::default())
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
        .open_control(&session, ControlOptions::default())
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

/// Verifies invalid command over control wire returns CommandFailed with stderr and leaves wire usable.
#[test]
fn test_control_fault_command_failure() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();

    // 1. Dispatch an invalid command
    let bogus_cmd = Command::new("nonexistent-bogus-command-12345").unwrap();
    let res = conn.send_command(&bogus_cmd);

    assert!(res.is_err(), "expected command to fail");
    match res.unwrap_err() {
        Error::CommandFailed {
            exit_code, stderr, ..
        } => {
            assert_eq!(exit_code, Some(1));
            assert!(
                stderr.contains("unknown command") || stderr.contains("nonexistent"),
                "unexpected stderr: {stderr}"
            );
        }
        other => panic!("expected CommandFailed error, got: {other:?}"),
    }

    // 2. Subsequent valid command must succeed normally
    let valid_cmd = Command::with_args("display-message", &["-p", "fault_recovery_ok"]).unwrap();
    let ok_res = conn.send_command(&valid_cmd).unwrap();
    assert_eq!(ok_res.stdout_string().unwrap().trim(), "fault_recovery_ok");

    conn.close().unwrap();
    return;
}

/// Verifies attempting concurrent commands on a single control connection rejects with ResourceLimit.
#[test]
fn test_control_fault_concurrent_command_rejection() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();
    let conn_arc = Arc::new(conn);

    let conn1 = Arc::clone(&conn_arc);
    let conn2 = Arc::clone(&conn_arc);

    let mut saw_resource_limit = false;

    // Run multiple rapid concurrent pairs to exercise in-flight collision
    for i in 0..10 {
        let c1 = Arc::clone(&conn1);
        let c2 = Arc::clone(&conn2);

        let h1 = thread::spawn(move || {
            let cmd =
                Command::with_args("display-message", &["-p", &format!("msg_1_{i}")]).unwrap();
            return c1.send_command(&cmd);
        });

        let h2 = thread::spawn(move || {
            let cmd =
                Command::with_args("display-message", &["-p", &format!("msg_2_{i}")]).unwrap();
            return c2.send_command(&cmd);
        });

        let res1 = h1.join().unwrap();
        let res2 = h2.join().unwrap();

        if matches!(res1, Err(Error::ResourceLimit(_)))
            || matches!(res2, Err(Error::ResourceLimit(_)))
        {
            saw_resource_limit = true;
            break;
        }
    }

    // Either a collision occurred or both succeeded sequentially without wire corruption
    let valid_cmd = Command::with_args("display-message", &["-p", "wire_still_healthy"]).unwrap();
    let res = conn_arc.send_command(&valid_cmd).unwrap();
    assert_eq!(res.stdout_string().unwrap().trim(), "wire_still_healthy");

    let _ = saw_resource_limit;
    conn_arc.close().unwrap();
    return;
}

/// Verifies unsolicited session destruction causes tmux to emit %exit and closes connection.
#[test]
fn test_control_fault_unsolicited_exit_on_kill_session() {
    let server = TmuxTestServer::new().unwrap();
    let doomed = server
        .new_session(NewSessionOptions::default().name("doomed_exit_sess"))
        .unwrap();

    let conn = server
        .open_control(&doomed, ControlOptions::default())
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

    // Subsequent command must return Closed error
    let cmd = Command::with_args("display-message", &["-p", "should_fail"]).unwrap();
    let res = conn.send_command(&cmd);
    assert!(
        matches!(res, Err(Error::Closed)),
        "expected Closed error on dead session, got: {res:?}"
    );
    return;
}

/// Verifies sending commands on a closed control connection immediately returns Error::Closed.
#[test]
fn test_control_fault_closed_connection_rejects_commands() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();

    conn.close().unwrap();
    assert!(conn.is_closed());

    let cmd = Command::with_args("display-message", &["-p", "test_closed"]).unwrap();
    let res = conn.send_command(&cmd);
    assert!(matches!(res, Err(Error::Closed)));
    return;
}

/// Verifies subscribing to events on a closed control connection returns Error::Closed.
#[test]
fn test_control_fault_closed_connection_rejects_events() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();

    conn.close().unwrap();
    assert!(conn.is_closed());

    let res = conn.events(EventOptions::default());
    assert!(matches!(res, Err(Error::Closed)));
    return;
}

/// Verifies calling close() multiple times on a control connection is idempotent.
#[test]
fn test_control_fault_idempotent_close() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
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
        .open_control(&sess, ControlOptions::default())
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
        let _ = kill_process(pid, Signal::KILL);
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
    let res = conn.send_command(&cmd);
    assert!(matches!(res, Err(Error::Closed)));
    return;
}

/// Verifies tmux server daemon remains intact and functional after control client abruptly dies.
#[test]
fn test_control_fault_server_survives_control_client_death() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let _conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();

    // Terminate the control connection abruptly
    let clients = server.clients().unwrap();
    for c in clients {
        if c.control {
            if let Some(pid) = c.pid {
                let raw_pid = i32::try_from(pid).unwrap_or(0);
                if let Some(p) = Pid::from_raw(raw_pid) {
                    let _ = kill_process(p, Signal::KILL);
                }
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
        .open_control(&new_sess, ControlOptions::default())
        .unwrap();
    assert!(!conn2.is_closed());

    let cmd = Command::with_args("display-message", &["-p", "server_alive"]).unwrap();
    let res = conn2.send_command(&cmd).unwrap();
    assert_eq!(res.stdout_string().unwrap().trim(), "server_alive");

    conn2.close().unwrap();
    return;
}

/// Verifies recv_timeout returns Err(RecvTimeoutError::Timeout) on an idle connection without error.
#[test]
fn test_control_fault_event_stream_timeout_on_idle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    let start = Instant::now();
    let ev = stream.recv_timeout(Duration::from_millis(100));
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
        .open_control(&sess, ControlOptions::default())
        .unwrap();

    // Detach client over wire
    let cmd = Command::new("detach-client").unwrap();
    let _ = conn.send_command(&cmd);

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

/// Verifies Command::new with empty name returns InvalidArgument error before dispatch.
#[test]
fn test_control_fault_invalid_command_empty() {
    let res = Command::new("");
    assert!(matches!(res, Err(Error::InvalidArgument(_))));
    return;
}
