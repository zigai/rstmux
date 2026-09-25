//! End-to-end regressions for defects found by comparing rstmux against gotmux and
//! against live tmux behavior.

use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use rstmux::clients::{PopupOptions, PromptOptions, RefreshOptions};
use rstmux::command::{Command, CommandSequence};
use rstmux::control::{ControlOptions, Event, EventOptions};
use rstmux::create::{NewSessionOptions, NewWindowOptions, Program, SplitOptions};
use rstmux::error::{Effect, Error, Result};
use rstmux::handles::Pane;
use rstmux::input::CaptureOptions;
use rstmux::options::{ListOptionOptions, SetOptionOptions};
use rstmux::snapshot::Consistency;
use rstmux::testing::TmuxTestServer;

fn first_pane(server: &TmuxTestServer) -> Result<Pane> {
    let info = server
        .panes()?
        .into_iter()
        .next()
        .ok_or_else(|| return Error::NotFound("fixture pane".to_string()))?;
    return info.handle(server.server().clone());
}

fn wait_for_capture(pane: &Pane, needle: &str) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let screen = pane.capture_string(CaptureOptions::default())?;
        if screen.contains(needle) || Instant::now() > deadline {
            return Ok(screen);
        }
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn run_sequence_executes_every_command() {
    let server = TmuxTestServer::new().unwrap();
    let seq = CommandSequence::new(vec![
        Command::with_args("display-message", &["-p", "one;"]).unwrap(),
        Command::with_args("display-message", &["-p", "two"]).unwrap(),
    ]);
    let result = server.run_sequence(&seq).unwrap();
    assert_eq!(result.exit_code, Some(0), "{:?}", result.stderr_str());
    assert_eq!(result.stdout, b"one;\ntwo\n");
}

#[test]
fn submit_types_text_and_presses_enter() {
    let server = TmuxTestServer::new().unwrap();
    let pane = first_pane(&server).unwrap();
    pane.submit("echo sub''mitted").unwrap();
    let screen = wait_for_capture(&pane, "submitted\n").unwrap();
    assert!(screen.contains("\nsubmitted\n"), "{screen}");
    assert!(!screen.contains("send-keys"), "{screen}");
}

#[test]
fn user_text_is_not_format_expanded() {
    let server = TmuxTestServer::new().unwrap();
    let pane = first_pane(&server).unwrap();
    pane.set_title("T#{session_name} ~/x $HOME").unwrap();
    assert_eq!(
        server
            .format(Some(pane.id().as_str()), "#{pane_title}")
            .unwrap(),
        "T#{session_name} ~/x $HOME"
    );

    let other = pane.split(Default::default()).unwrap();
    let link = other
        .break_out(rstmux::BreakPaneOptions {
            name: Some("w#{session_name}".to_string()),
            detached: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(link.window().unwrap().name().unwrap(), "w#{session_name}");
}

#[test]
fn environment_list_keeps_embedded_newlines() {
    let server = TmuxTestServer::new().unwrap();
    let env = server.global_environment();
    env.set("RSTMUX_MULTILINE", "a\nFORGED=1 \"$q\"").unwrap();
    let list = env.list().unwrap();
    assert_eq!(
        list.get("RSTMUX_MULTILINE"),
        Some(&Some("a\nFORGED=1 \"$q\"".to_string()))
    );
    assert!(!list.contains_key("FORGED"));

    // Exported shell functions put names that are not shell identifiers in the environment.
    server
        .run(&Command::with_args("set-environment", &["-g", "BASH_FUNC_x%%", "() { :; }"]).unwrap())
        .unwrap();
    let list = env.list().unwrap();
    assert_eq!(
        list.get("BASH_FUNC_x%%"),
        Some(&Some("() { :; }".to_string()))
    );
}

#[test]
fn option_listings_are_decoded_like_get() {
    let server = TmuxTestServer::new().unwrap();
    let options = server.global_session_options();
    options.set_user("rstmux-list", "a \"b\" ~/c").unwrap();
    let listed = options
        .list(ListOptionOptions::default())
        .unwrap()
        .into_iter()
        .find(|entry| return entry.name == "@rstmux-list")
        .unwrap();
    assert_eq!(listed.value.as_deref(), Some("a \"b\" ~/c"));
    assert_eq!(
        options.user("rstmux-list").unwrap().as_deref(),
        Some("a \"b\" ~/c")
    );
}

#[test]
fn window_link_move_and_link_report_the_new_slot() {
    let server = TmuxTestServer::new().unwrap();
    let source = server.require_session("fixture").unwrap();
    let target = server
        .new_session(NewSessionOptions::default().name("target"))
        .unwrap();
    let link = source
        .new_window(NewWindowOptions::default().name("mover"))
        .unwrap();

    let moved = link.move_to(target.id(), Some(7), false).unwrap();
    assert_eq!(moved.index(), 7);
    assert_eq!(moved.session_id(), target.id());
    assert_eq!(moved.window().unwrap().name().unwrap(), "mover");

    let linked = moved
        .window()
        .unwrap()
        .link(source.id(), None, false)
        .unwrap();
    let listed = source
        .windows()
        .unwrap()
        .into_iter()
        .find(|window| return &window.window_id == moved.window_id())
        .unwrap();
    assert_eq!(linked.index(), listed.index);
}

#[test]
fn session_group_target_must_match_exactly() {
    let server = TmuxTestServer::new().unwrap();
    server
        .new_session(NewSessionOptions::default().name("grpbase"))
        .unwrap();
    let prefix_only = NewSessionOptions {
        group: Some("grp".to_string()),
        ..Default::default()
    };
    assert!(server.new_session(prefix_only).unwrap_err().is_not_found());

    let exact = NewSessionOptions {
        group: Some("grpbase".to_string()),
        ..Default::default()
    };
    let member = server.new_session(exact).unwrap();
    let info = server
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| return &session.id == member.id())
        .unwrap();
    assert_eq!(info.group.as_deref(), Some("grpbase"));
}

#[test]
fn duplicate_sessions_are_reported_as_already_existing() {
    let server = TmuxTestServer::new().unwrap();
    assert!(
        server
            .new_session(NewSessionOptions::default().name("fixture"))
            .unwrap_err()
            .is_already_exists()
    );
}

#[test]
fn window_link_handles_refuse_a_renumbered_slot() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let link = session
        .new_window(NewWindowOptions::default().name("slot"))
        .unwrap();
    let moved = link.move_to(session.id(), Some(9), false).unwrap();
    assert!(matches!(
        link.select().unwrap_err().root_cause(),
        Error::LinkChanged
    ));
    moved.select().unwrap();
}

#[test]
fn handles_refuse_a_replacement_daemon() {
    let server = TmuxTestServer::new().unwrap();
    let pane = first_pane(&server).unwrap();
    server.run(&Command::new("kill-server").unwrap()).unwrap();
    server
        .new_session(
            NewSessionOptions::default()
                .name("fixture")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();
    // The replacement daemon reuses pane IDs, so an unguarded action would hit the
    // new daemon's pane.
    assert!(matches!(
        pane.send_text("x").unwrap_err().root_cause(),
        Error::ServerChanged
    ));
}

#[test]
fn control_output_lines_starting_with_percent_are_data() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(&session, ControlOptions::default())
        .unwrap();
    let panes = conn
        .send_command(
            &Command::with_args(
                "list-panes",
                &["-t", session.id().as_str(), "-F", "#{pane_id}"],
            )
            .unwrap(),
        )
        .unwrap();
    assert!(panes.stdout_str().unwrap().starts_with('%'), "{panes:?}");

    // if-shell runs its commands as separate output blocks; all belong to this request.
    let nested = conn
        .send_command(
            &Command::with_args("if-shell", &["-F", "1", "display -p a ; display -p b"]).unwrap(),
        )
        .unwrap();
    assert_eq!(nested.stdout, b"a\nb\n");
    let next = conn
        .send_command(&Command::with_args("display-message", &["-p", "next"]).unwrap())
        .unwrap();
    assert_eq!(next.stdout, b"next\n");
    conn.close().unwrap();
}

#[test]
fn control_survives_multibyte_characters_split_across_output() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pane = first_pane(&server).unwrap();
    let conn = server
        .open_control(&session, ControlOptions::default())
        .unwrap();
    let events = conn.events(EventOptions::default()).unwrap();
    pane.submit(r"printf '\303'; sleep 0.2; printf '\251\n'")
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut output = Vec::new();
    while !output.windows(2).any(|w| return w == b"\xc3\xa9") && Instant::now() < deadline {
        if let Ok(Event::Output { data, .. }) = events.recv_timeout(Duration::from_millis(100)) {
            output.extend(data);
        }
    }
    assert!(
        output.windows(2).any(|w| return w == b"\xc3\xa9"),
        "{output:?}"
    );
    assert!(!conn.is_closed());
    conn.send_command(&Command::with_args("display-message", &["-p", "alive"]).unwrap())
        .unwrap();
    conn.close().unwrap();
}

#[test]
fn slow_event_subscriber_does_not_stall_commands() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pane = first_pane(&server).unwrap();
    let conn = server
        .open_control(&session, ControlOptions::default())
        .unwrap();
    let slow = conn
        .events(EventOptions {
            capacity: 1,
            pane_id: None,
        })
        .unwrap();
    pane.submit("for i in 1 2 3 4 5 6 7 8; do echo $i; done")
        .unwrap();
    wait_for_capture(&pane, "\n8\n").unwrap();

    let start = Instant::now();
    let result = conn
        .send_command(&Command::with_args("display-message", &["-p", "alive"]).unwrap())
        .unwrap();
    assert_eq!(result.stdout, b"alive\n");
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(slow.events_lost());
    conn.close().unwrap();
}

#[test]
fn client_popup_uses_start_directory_and_prompt_targets_the_client() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(&session, ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("cwd");
    client
        .popup(PopupOptions {
            dir: Some(dir.path().to_path_buf()),
            close_on_exit: true,
            program: Some(Program::shell(format!("pwd -P > '{}'", marker.display()))),
            ..Default::default()
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(25));
    }
    let cwd = fs::read_to_string(&marker).unwrap();
    assert_eq!(
        cwd.trim_end(),
        dir.path().canonicalize().unwrap().to_str().unwrap()
    );

    client
        .prompt(
            "Name #{session_name}:",
            PromptOptions {
                template: Some("display-message -p %%".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    conn.close().unwrap();
}

#[test]
fn stderr_is_redacted_from_error_display() {
    let server = TmuxTestServer::new().unwrap();
    let secret = "super-secret-token-12345";
    let err = server
        .global_session_options()
        .set(
            "pane-base-index",
            SetOptionOptions {
                value: Some(secret.to_string()),
                ..Default::default()
            },
        )
        .unwrap_err();

    let display_str = format!("{err}");
    assert!(
        !display_str.contains(secret),
        "error Display must not leak stderr payload: {display_str}"
    );
    assert!(
        err.stderr().is_some_and(|s| return s.contains(secret)),
        "stderr accessor must still provide raw output: {:?}",
        err.stderr()
    );
}

#[test]
fn command_effects_and_outcomes_are_reported() {
    let server = TmuxTestServer::new().unwrap();

    // 1. Invalid argument before spawn -> NotSent
    let invalid = server.new_session(NewSessionOptions::default().name("bad:colon"));
    let err_invalid = invalid.unwrap_err();
    assert_eq!(err_invalid.effect(), Effect::NotSent);

    // 2. Explicit rejection by daemon -> Rejected
    let dup = server.new_session(NewSessionOptions::default().name("fixture"));
    let err_dup = dup.unwrap_err();
    assert_eq!(err_dup.effect(), Effect::Rejected);

    // 3. Stale handle rejected by daemon -> Rejected
    let session = server.require_session("fixture").unwrap();
    let win = session
        .new_window(NewWindowOptions::default().name("effects_test"))
        .unwrap();
    let pane1 = win.window().unwrap().active_pane().unwrap();
    let pane2 = pane1.split(SplitOptions::default()).unwrap();
    pane2.kill().unwrap();
    let err_killed = pane2.send_text("hello").unwrap_err();
    assert!(err_killed.is_not_found());
    assert_eq!(err_killed.effect(), Effect::Rejected);
}

#[test]
fn client_identity_guard_detects_disconnected_client() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(&session, ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    // While client is connected, guarded actions succeed
    client.refresh(RefreshOptions::default()).unwrap();

    // Close the client connection
    conn.close().unwrap();
    thread::sleep(Duration::from_millis(50));

    // Stale Client handle must be rejected with ClientChanged and NotSent
    let err = client.detach().unwrap_err();
    assert!(
        matches!(err.root_cause(), Error::ClientChanged),
        "expected ClientChanged, got: {err:?}"
    );
    assert_eq!(err.effect(), Effect::NotSent);
}

#[test]
fn handle_info_and_format_queries_metadata() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pane = first_pane(&server).unwrap();

    // Pane info & format
    let p_info = pane.info().unwrap();
    assert_eq!(&p_info.id, pane.id());
    let p_fmt = pane.format("#{pane_id}").unwrap();
    assert_eq!(String::from_utf8(p_fmt).unwrap().trim(), pane.id().as_str());

    let p_multi = pane
        .format_multi(&["#{pane_width}", "#{pane_height}"])
        .unwrap();
    assert_eq!(p_multi.len(), 2);

    // Session info & format
    let s_info = session.info().unwrap();
    assert_eq!(&s_info.id, session.id());
    let s_fmt = session.format("#{session_name}").unwrap();
    assert_eq!(String::from_utf8(s_fmt).unwrap().trim(), "fixture");

    // Window info & format
    let win = session
        .new_window(NewWindowOptions::default().name("testwin"))
        .unwrap();
    let w_handle = win.window().unwrap();
    let w_info = w_handle.info().unwrap();
    assert_eq!(&w_info.id, win.window_id());
    let w_fmt = w_handle.format("#{window_name}").unwrap();
    assert_eq!(String::from_utf8(w_fmt).unwrap().trim(), "testwin");

    // WindowLink info & format
    let l_info = win.info().unwrap();
    assert_eq!(&l_info.window_id, win.window_id());
    assert_eq!(l_info.index, win.index());

    // Client info & format via control client
    let conn = server
        .open_control(&session, ControlOptions::default())
        .unwrap();
    let c_handle = conn.client().unwrap();
    let c_info = c_handle.info().unwrap();
    assert_eq!(&c_info.name, c_handle.name());
    let c_fmt = c_handle.format("#{client_name}").unwrap();
    assert_eq!(
        String::from_utf8(c_fmt).unwrap().trim(),
        c_handle.name().as_str()
    );
    conn.close().unwrap();
}

#[test]
fn server_snapshot_captures_consistent_graph() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pane = first_pane(&server).unwrap();

    let snap = server.server().snapshot().unwrap();
    assert_eq!(snap.consistency(), Consistency::Consistent);
    assert_eq!(snap.missing_count(), 0);
    assert!(snap.missing_references().is_empty());

    assert!(!snap.sessions().is_empty());
    assert!(!snap.windows().is_empty());
    assert!(!snap.links().is_empty());
    assert!(!snap.panes().is_empty());

    assert!(snap.session(session.id()).is_some());
    assert!(snap.pane(pane.id()).is_some());

    // Resolvers produce valid handles
    let resolved_sess = snap.resolve_session(session.id(), server.server()).unwrap();
    assert_eq!(resolved_sess.id(), session.id());

    let resolved_pane = snap.resolve_pane(pane.id(), server.server()).unwrap();
    assert_eq!(resolved_pane.id(), pane.id());
}
