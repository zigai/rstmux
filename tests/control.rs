//! Integration tests for control mode (`-C` / `-CC`) streaming and event notifications.

use std::ffi::OsStr;
use std::time::Duration;

use rstmux::command::Command;
use rstmux::control::{ControlNewSessionOptions, ControlOptions, Event, EventOptions};
use rstmux::create::{Direction, NewWindowOptions, SplitOptions};
use rstmux::testing::TmuxTestServer;

#[test]
fn test_control_mode_send_command() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    assert!(!conn.is_closed());

    // Send a command over the control wire
    let cmd = Command::with_args("display-message", &["-p", "hello from control"]).unwrap();
    let res = conn.send_command(&cmd).unwrap();
    assert_eq!(res.exit_code, Some(0));
    assert!(res.stdout_string().unwrap().contains("hello from control"));

    conn.close().unwrap();
    assert!(conn.is_closed());
}

#[test]
fn typed_control_operations_and_explicit_subprocess_lifetime() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let connection = fixture
        .open_control(session.id(), ControlOptions::default())
        .unwrap();
    let typed = connection.server();
    assert_eq!(typed.transport(), rstmux::Transport::Control);
    let pane = typed
        .panes()
        .unwrap()
        .remove(0)
        .handle(typed.clone())
        .unwrap();
    pane.set_title("control-title").unwrap();
    assert_eq!(pane.info().unwrap().title, "control-title");
    let raw = Command::new("display-message").unwrap();
    assert!(matches!(
        typed.run(&raw).unwrap_err().root_cause(),
        rstmux::Error::TransportUnsupported(_)
    ));
    assert!(matches!(
        pane.capture(Default::default()).unwrap_err().root_cause(),
        rstmux::Error::TransportUnsupported(_)
    ));
    typed
        .global_environment()
        .set("RSTMUX_CONTROL_VALUE", "present")
        .unwrap();
    typed
        .global_session_options()
        .set_user("@control_value", "present")
        .unwrap();
    assert!(matches!(
        typed
            .global_environment()
            .get("RSTMUX_CONTROL_VALUE")
            .unwrap_err()
            .root_cause(),
        rstmux::Error::TransportUnsupported(_)
    ));
    assert!(matches!(
        typed
            .global_session_options()
            .user("@control_value")
            .unwrap_err()
            .root_cause(),
        rstmux::Error::TransportUnsupported(_)
    ));
    let subprocess = connection.subprocess_server();
    assert_eq!(
        subprocess
            .global_environment()
            .get("RSTMUX_CONTROL_VALUE")
            .unwrap()
            .value
            .as_deref(),
        Some("present")
    );
    assert_eq!(
        subprocess
            .global_session_options()
            .user("@control_value")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("present"))
    );
    assert_eq!(
        subprocess.probe().unwrap().identity,
        *pane.info().unwrap().identity()
    );
    connection.close().unwrap();
    assert!(subprocess.probe().is_err());
}

#[test]
fn read_only_control_client_completes_reads_and_rejects_mutations() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let original = fixture.panes().unwrap().remove(0);
    let connection = fixture
        .open_control(
            session.id(),
            ControlOptions {
                client_flags: vec!["read-only".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
    let typed = connection.server();
    match typed.panes() {
        Ok(mut panes) => {
            let pane = panes.remove(0).handle(typed).unwrap();
            let error = pane.set_title("must-not-change").unwrap_err();
            assert!(matches!(
                error.root_cause(),
                rstmux::Error::TransportUnsupported(_)
            ));
            assert_eq!(error.effect(), rstmux::Effect::NotSent);
            assert_eq!(fixture.panes().unwrap().remove(0).title, original.title);
        }
        Err(error) => {
            assert!(matches!(
                error.root_cause(),
                rstmux::Error::TransportUnsupported(_)
            ));
        }
    }

    connection.close().unwrap();
}

#[test]
fn test_control_mode_event_streaming() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let stream = conn.events(EventOptions::default()).unwrap();

    // Trigger an event: rename session
    sess.rename("streaming-sess").unwrap();

    // Read event from stream with timeout
    let mut saw_session_renamed = false;
    for _ in 0..10 {
        if let Ok(Event::SessionRenamed { name, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && name == "streaming-sess"
        {
            saw_session_renamed = true;
            break;
        }
    }
    assert!(saw_session_renamed, "expected %session-renamed event");

    // Trigger another event: create window
    let link = sess
        .new_window(NewWindowOptions::default().name("event-win"))
        .unwrap();

    let mut saw_window_add = false;
    for _ in 0..10 {
        if let Ok(Event::WindowAdd { window_id, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && &window_id == link.window_id()
        {
            saw_window_add = true;
            break;
        }
    }
    assert!(saw_window_add, "expected %window-add event");

    // Trigger another event: split pane causing layout change
    let win = link.window().unwrap();
    let pane = win.active_pane().unwrap();
    pane.split(SplitOptions::default().direction(Direction::Horizontal))
        .unwrap();

    let mut saw_layout_change = false;
    for _ in 0..10 {
        if let Ok(Event::LayoutChange { window_id, .. }) =
            stream.recv_timeout(Duration::from_millis(300))
            && &window_id == win.id()
        {
            saw_layout_change = true;
            break;
        }
    }
    assert!(saw_layout_change, "expected %layout-change event");

    conn.close().unwrap();
}

#[test]
fn test_control_new_session() {
    let server = TmuxTestServer::new().unwrap();
    let (conn, session) = server
        .open_control_new_session(ControlNewSessionOptions {
            name: Some("ctrl-new-sess".to_string()),
            tmux_env: Some([("RSTMUX_STARTUP".to_string(), "native-value".to_string())].into()),
            ..Default::default()
        })
        .unwrap();

    assert!(!conn.is_closed());
    assert_eq!(
        session.id().as_str(),
        server
            .require_session("ctrl-new-sess")
            .unwrap()
            .id()
            .as_str()
    );
    assert_eq!(
        conn.subprocess_server()
            .require_session("ctrl-new-sess")
            .unwrap()
            .environment()
            .get("RSTMUX_STARTUP")
            .unwrap()
            .value
            .as_deref(),
        Some("native-value")
    );

    let cmd = Command::with_args("display-message", &["-p", "-F", "#{session_name}"]).unwrap();
    let res = conn.send_command(&cmd).unwrap();
    assert_eq!(res.stdout_string().unwrap().trim(), "ctrl-new-sess");

    conn.close().unwrap();
}

#[test]
fn no_echo_control_preserves_carriage_returns() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let connection = server
        .open_control(
            session.id(),
            ControlOptions {
                no_echo: true,
                ..Default::default()
            },
        )
        .unwrap();
    let command = Command::with_args("display-message", &["-p", "one\rtwo"]).unwrap();
    let result = connection.send_command(&command).unwrap();
    assert_eq!(result.stdout, b"one\rtwo\n");
    connection.close().unwrap();
}
