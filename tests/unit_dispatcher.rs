//! Unit tests for interactive control mode command queueing, sequential dispatch,
//! response matching, in-flight conflict handling, and connection lifecycle.

use std::env;
use std::io::{Read, Write};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use parking_lot::Mutex;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use rstmux::command::Command;
use rstmux::config::StartPolicy;
use rstmux::control::SubscriptionTarget;
use rstmux::control::{ControlOptions, Event, EventOptions};
use rstmux::error::Error;
use rstmux::testing::TmuxTestServer;

/// Verifies sequential commands dispatched over a single control connection
/// execute in strict sequence and return matching responses.
#[test]
fn test_dispatcher_sequential_dispatch() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    // First command
    let cmd1 = Command::with_args("display-message", &["-p", "first-sequence"]).unwrap();
    let res1 = conn.send_command(&cmd1).unwrap();
    assert_eq!(res1.exit_code, Some(0));
    assert!(res1.stdout_string().unwrap().contains("first-sequence"));

    // Second command
    let cmd2 = Command::with_args("display-message", &["-p", "second-sequence"]).unwrap();
    let res2 = conn.send_command(&cmd2).unwrap();
    assert_eq!(res2.exit_code, Some(0));
    assert!(res2.stdout_string().unwrap().contains("second-sequence"));

    // Third command
    let cmd3 = Command::with_args("display-message", &["-p", "third-sequence"]).unwrap();
    let res3 = conn.send_command(&cmd3).unwrap();
    assert_eq!(res3.exit_code, Some(0));
    assert!(res3.stdout_string().unwrap().contains("third-sequence"));

    conn.close().unwrap();
}

/// Verifies commands returning multiline stdout (between `%begin` and `%end`)
/// preserve all output lines and terminate cleanly with exit code 0.
#[test]
fn test_dispatcher_multiline_response_matching() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let cmd = Command::with_args("display-message", &["-p", "alpha\nbeta\ngamma\ndelta"]).unwrap();
    let res = conn.send_command(&cmd).unwrap();

    assert_eq!(res.exit_code, Some(0));
    let stdout = res.stdout_string().unwrap();
    assert!(stdout.contains("alpha"));
    assert!(stdout.contains("beta"));
    assert!(stdout.contains("gamma"));
    assert!(stdout.contains("delta"));

    conn.close().unwrap();
}

/// Verifies invalid tmux commands retain non-zero exit status and diagnostics.
#[test]
fn test_dispatcher_command_failure_diagnostics() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    // Invalid flag to trigger %error from tmux
    let cmd = Command::with_args("display-message", &["-invalid-flag-xyz"]).unwrap();
    let res = conn.send_command(&cmd);

    let error = res.unwrap_err();
    assert!(matches!(error.root_cause(), Error::CommandFailed));
    let result = error.command_result().unwrap();
    assert_eq!(result.exit_code, Some(1));
    assert!(
        !result.stderr.is_empty(),
        "expected diagnostic error message in stderr"
    );

    conn.close().unwrap();
}

/// Verifies attempting concurrent commands while one is in-flight on the same control connection
/// returns [`Error::ResourceLimit`] to protect protocol serialization.
#[test]
fn test_dispatcher_concurrent_command_conflict() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let mut handles = Vec::new();
    for i in 0..10 {
        let c = conn.clone();
        handles.push(thread::spawn(move || {
            let cmd =
                Command::with_args("display-message", &["-p", &format!("probe-{i}")]).unwrap();
            return c.send_command(&cmd);
        }));
    }

    let results: Vec<_> = handles
        .into_iter()
        .map(|h| return h.join().unwrap())
        .collect();
    let has_ok = results.iter().any(|r| return r.is_ok());
    assert!(has_ok);

    for res in &results {
        if let Err(e) = res {
            assert!(matches!(e, Error::ResourceLimit(_)));
        }
    }

    conn.close().unwrap();
}

/// Verifies sending commands after connection closure reports the terminal cause.
#[test]
fn test_dispatcher_post_close_command_rejection() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    conn.close().unwrap();
    assert!(conn.is_closed());

    let cmd = Command::with_args("display-message", &["-p", "post-close"]).unwrap();
    let res = conn.send_command(&cmd);

    assert!(matches!(
        res.unwrap_err()
            .control_failure()
            .map(|failure| return failure.kind().clone()),
        Some(rstmux::ControlFailureKind::Closed)
    ));
}

/// Verifies [`rstmux::control::ControlConnection::is_closed`] accurately reflects
/// active versus closed connection state across the connection lifecycle.
#[test]
fn test_dispatcher_connection_state_lifecycle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    assert!(
        !conn.is_closed(),
        "newly opened connection should be active"
    );

    conn.close().unwrap();
    assert!(
        conn.is_closed(),
        "connection should be closed after close()"
    );

    // Repeated close calls should remain safe and idempotent
    assert!(conn.close().is_ok());
    assert!(conn.is_closed());
}

/// Verifies multiple concurrent threads calling `conn.close()` is thread-safe, idempotent,
/// and does not panic or deadlock.
#[test]
fn test_dispatcher_concurrent_close_safe() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let mut handles = Vec::new();
    for _ in 0..8 {
        let conn_clone = conn.clone();
        handles.push(thread::spawn(move || {
            conn_clone.close().unwrap();
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    assert!(conn.is_closed());
}

/// Verifies background event notifications stream concurrently without interfering with
/// command execution or corrupting request/response framing.
#[test]
fn test_dispatcher_event_stream_while_dispatching() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let stream = conn.events(EventOptions::default()).unwrap();

    // Command before mutation
    let cmd1 = Command::with_args("display-message", &["-p", "before-event"]).unwrap();
    let res1 = conn.send_command(&cmd1).unwrap();
    assert!(res1.stdout_string().unwrap().contains("before-event"));

    // Mutation causing event notification
    sess.rename("dispatched-rename-sess").unwrap();

    // Command immediately following mutation
    let cmd2 = Command::with_args("display-message", &["-p", "after-event"]).unwrap();
    let res2 = conn.send_command(&cmd2).unwrap();
    assert!(res2.stdout_string().unwrap().contains("after-event"));

    // Read event from stream
    let mut saw_event = false;
    for _ in 0..20 {
        if let Ok(ev) = stream.recv_timeout(Duration::from_millis(100))
            && matches!(
                ev,
                Event::SessionRenamed { .. } | Event::SessionChanged { .. }
            )
        {
            saw_event = true;
            break;
        }
    }
    assert!(saw_event, "expected session event notification on stream");

    conn.close().unwrap();
}

/// Verifies subscribing to format variables via `refresh-client -B` through `conn.watch_format`.
#[test]
fn test_dispatcher_watch_format() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let res = conn.watch_format(
        "my_format_var",
        SubscriptionTarget::AllPanes,
        "#{session_name}",
    );
    assert!(res.is_ok(), "watch_format should succeed: {res:?}");

    conn.close().unwrap();
}

/// Verifies format variable watching rejects invalid strings containing embedded NUL bytes.
#[test]
fn test_dispatcher_watch_format_invalid_arguments() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    // Embedded NUL in format variable name
    let res1 = conn.watch_format("bad\0name", SubscriptionTarget::AllPanes, "#{session_name}");
    assert!(
        matches!(res1, Err(Error::InvalidArgument(_))),
        "expected InvalidArgument on NUL name"
    );

    // Embedded NUL in format specification
    let res2 = conn.watch_format(
        "good_name",
        SubscriptionTarget::AllPanes,
        "#{session_name}\0bad",
    );
    assert!(
        matches!(res2, Err(Error::InvalidArgument(_))),
        "expected InvalidArgument on NUL format"
    );

    conn.close().unwrap();
}

/// Verifies enabling and disabling pane output forwarding via `refresh-client -A`.
#[test]
fn test_dispatcher_set_pane_output() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let pane = sess.windows().unwrap()[0]
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap()
        .active_pane()
        .unwrap();

    // Enable pane output
    let res_on = conn.set_pane_output(&pane, true);
    assert!(
        res_on.is_ok(),
        "set_pane_output on should succeed: {res_on:?}"
    );

    // Disable pane output
    let res_off = conn.set_pane_output(&pane, false);
    assert!(
        res_off.is_ok(),
        "set_pane_output off should succeed: {res_off:?}"
    );

    conn.close().unwrap();
}

/// Verifies `conn.client()` identifies the client terminal associated with the control connection.
#[test]
fn test_dispatcher_client_lookup() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let client = conn.client().unwrap();
    assert!(
        !client.name().as_str().is_empty(),
        "client terminal name should not be empty"
    );

    conn.close().unwrap();
}

/// Verifies establishing a control connection with echo disabled (`-CC` flag via `no_echo: true`)
/// executes commands and receives responses cleanly.
#[test]
fn test_dispatcher_no_echo_control_connection() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();

    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());
    let mut cmd = CommandBuilder::new(binary);
    cmd.env("TERM", "xterm-256color");

    if let Ok(p) = env::var("PATH") {
        cmd.env("PATH", p);
    }
    for a in server.base_args(StartPolicy::ExistingOnly) {
        cmd.arg(a);
    }
    cmd.arg("-CC");
    cmd.arg("attach-session");
    cmd.arg("-t");
    cmd.arg(sess.id().as_str());

    let mut child = pair.slave.spawn_command(cmd).unwrap();
    drop(pair.slave);
    let mut writer = pair.master.take_writer().unwrap();
    let mut reader = pair.master.try_clone_reader().unwrap();

    let output = Arc::new(Mutex::new(Vec::new()));
    let out_clone = Arc::clone(&output);
    let _reader = thread::spawn(move || {
        let mut buf = [0u8; 1024];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Some(chunk) = buf.get(..n) {
                out_clone.lock().extend_from_slice(chunk);
            }
        }
    });

    thread::sleep(Duration::from_millis(200));

    writer
        .write_all(b"display-message -p no-echo-verified\n")
        .unwrap();
    writer.flush().unwrap();

    thread::sleep(Duration::from_millis(200));

    let guard = output.lock();
    let out = String::from_utf8_lossy(&guard).to_string();
    assert!(out.contains("no-echo-verified"));

    if let Err(error) = child.kill() {
        assert!(
            child.try_wait().unwrap().is_some(),
            "failed to stop PTY child: {error}"
        );
    }
    child.wait().unwrap();
}
