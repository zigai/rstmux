//! High-level operations must report tmux failures while raw commands retain status.

use rstmux::clients::{Menu, MenuItem, MenuOptions};
use rstmux::command::{Command, CommandSequence};
use rstmux::config::Config;
use rstmux::create::SplitOptions;
use rstmux::environment::EnvironmentScope;
use rstmux::hooks::HookScope;
use rstmux::options::SetOptionOptions;
use rstmux::testing::TmuxTestServer;
use rstmux::{Error, Server, SessionId};

#[test]
fn rejected_option_value_is_an_error_but_raw_status_is_inspectable() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let result = session.options().set(
        "mouse",
        SetOptionOptions {
            value: Some("not-a-boolean".to_string()),
            ..Default::default()
        },
    );
    assert!(matches!(result, Err(Error::CommandFailed {
        command, exit_code: Some(1), stderr,
    }) if command == "set-option" && stderr.contains("bad value")));

    let command = Command::with_args(
        "set-option",
        &["-t", session.id().as_str(), "mouse", "not-a-boolean"],
    )
    .unwrap();
    let raw = fixture.run(&command).unwrap();
    assert_eq!(raw.exit_code, Some(1));
    assert!(raw.stderr_str().unwrap().contains("bad value"));
    let raw_sequence = fixture
        .run_sequence(&CommandSequence::new(vec![command]))
        .unwrap();
    assert_eq!(raw_sequence.exit_code, Some(1));
}

#[test]
fn scoped_operations_report_missing_targets() {
    let fixture = TmuxTestServer::new().unwrap();
    let missing = SessionId::new("$999999").unwrap();
    let environment = EnvironmentScope::session(fixture.server().clone(), missing.clone());
    for result in [
        environment.set("RSTMUX_TEST", "value"),
        environment.set_hidden("RSTMUX_TEST", "value"),
        environment.unset("RSTMUX_TEST"),
        environment.remove("RSTMUX_TEST"),
    ] {
        assert!(matches!(result, Err(Error::CommandFailed { .. })));
    }
    assert!(matches!(
        environment.get("RSTMUX_TEST"),
        Err(Error::CommandFailed { .. })
    ));
    assert!(matches!(
        environment.list(),
        Err(Error::CommandFailed { .. })
    ));

    let hooks = HookScope::session(fixture.server().clone(), missing);
    let sequence = CommandSequence::new(vec![Command::new("display-message").unwrap()]);
    for result in [
        hooks.set("after-split-window", &sequence),
        hooks.append("after-split-window", &sequence),
        hooks.unset("after-split-window"),
    ] {
        assert!(
            matches!(result, Err(Error::CommandFailed { .. })),
            "{result:?}"
        );
    }
    assert!(matches!(hooks.list(), Err(Error::CommandFailed { .. })));
}

#[test]
fn missing_values_remain_optional() {
    let fixture = TmuxTestServer::new().unwrap();
    assert_eq!(
        fixture.global_environment().get("RSTMUX_MISSING").unwrap(),
        None
    );
    assert_eq!(
        fixture
            .global_session_options()
            .user("rstmux-missing")
            .unwrap(),
        None
    );
}

#[test]
fn unavailable_server_is_not_a_successful_operation_or_lookup() {
    let directory = tempfile::tempdir().unwrap();
    let server =
        Server::new(Config::new().socket_path(directory.path().join("missing.sock"))).unwrap();
    assert!(matches!(
        server.signal("channel"),
        Err(Error::CommandFailed { .. })
    ));
    assert!(matches!(
        server.unlock("channel"),
        Err(Error::CommandFailed { .. })
    ));
    assert!(matches!(
        server.find_session("missing"),
        Err(Error::CommandFailed { .. })
    ));
    assert!(matches!(
        server.require_session("missing"),
        Err(Error::CommandFailed { .. })
    ));
    assert!(matches!(server.buffers(), Err(Error::CommandFailed { .. })));
    assert!(matches!(
        server.global_session_options().get("mouse"),
        Err(Error::CommandFailed { .. })
    ));
}

#[test]
fn find_session_distinguishes_presence_absence_and_invalid_input() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.find_session("fixture").unwrap().unwrap();
    let by_id = fixture
        .find_session(session.id().as_str())
        .unwrap()
        .unwrap();
    assert_eq!(session.id(), by_id.id());
    assert!(fixture.find_session("absent").unwrap().is_none());
    assert!(matches!(
        fixture.require_session("absent"),
        Err(Error::NotFound(_))
    ));
    for invalid in ["", "bad\0name"] {
        assert!(matches!(
            fixture.find_session(invalid),
            Err(Error::InvalidArgument(_))
        ));
    }
}

#[test]
fn nested_commands_preserve_argument_boundaries() {
    let fixture = TmuxTestServer::new().unwrap();
    let value = "space ; $HOME 'quotes' \"double\" \\ {braces}";
    let sequence = CommandSequence::new(vec![
        Command::with_args("set-option", &["-g", "@first", value]).unwrap(),
        Command::with_args("set-option", &["-g", "@second", ""]).unwrap(),
    ]);
    fixture
        .global_hooks()
        .set("client-attached", &sequence)
        .unwrap();
    fixture.global_hooks().run("client-attached").unwrap();
    assert_eq!(
        fixture
            .global_session_options()
            .user("first")
            .unwrap()
            .as_deref(),
        Some(value)
    );
    assert_eq!(
        fixture
            .global_session_options()
            .user("second")
            .unwrap()
            .as_deref(),
        Some("")
    );

    let then_command = Command::with_args("set-option", &["-g", "@branch", value]).unwrap();
    let else_command = Command::with_args("set-option", &["-g", "@branch", ""]).unwrap();
    fixture
        .if_format("1", &then_command, Some(&else_command))
        .unwrap();
    assert_eq!(
        fixture
            .global_session_options()
            .user("branch")
            .unwrap()
            .as_deref(),
        Some(value)
    );
    fixture
        .if_format("0", &then_command, Some(&else_command))
        .unwrap();
    assert_eq!(
        fixture
            .global_session_options()
            .user("branch")
            .unwrap()
            .as_deref(),
        Some("")
    );
}

#[test]
fn empty_menu_entry_is_not_encoded_as_a_separator() {
    let fixture = TmuxTestServer::new().unwrap();
    let pane = fixture
        .panes()
        .unwrap()
        .remove(0)
        .handle(fixture.server().clone())
        .unwrap();
    let entry = MenuItem::entry("", None, None);
    assert!(!entry.is_separator());
    let menu = Menu::new("Actions", vec![entry]);
    assert!(matches!(
        pane.menu(&menu, MenuOptions::default()),
        Err(Error::InvalidArgument(_))
    ));
}

#[test]
fn submit_reports_a_missing_pane() {
    let fixture = TmuxTestServer::new().unwrap();
    let pane = fixture
        .panes()
        .unwrap()
        .remove(0)
        .handle(fixture.server().clone())
        .unwrap();
    let other = pane.split(SplitOptions::default()).unwrap();
    other.kill().unwrap();
    assert!(matches!(
        other.submit("echo hello"),
        Err(Error::CommandFailed { .. })
    ));
}
