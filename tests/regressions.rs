//! End-to-end regressions for defects found by comparing rstmux against gotmux and
//! against live tmux behavior.

use std::ffi::OsStr;
use std::thread;
use std::time::{Duration, Instant};

use rstmux::clients::RefreshOptions;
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
        b"T#{session_name} ~/x $HOME"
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
fn capture_with_title_preserves_framing_and_content() {
    let server = TmuxTestServer::new().unwrap();
    let pane = first_pane(&server).unwrap();
    let title = "framed title";

    pane.submit("printf 'capture marker\\n'").unwrap();
    wait_for_capture(&pane, "capture marker").unwrap();
    pane.set_title(title).unwrap();
    assert_eq!(pane.format("#{pane_title}").unwrap(), title.as_bytes());

    let captured = pane.capture_with_title(CaptureOptions::default()).unwrap();
    assert_eq!(captured.title, title);
    assert!(
        captured
            .output
            .windows(b"capture marker".len())
            .any(|part| return part == b"capture marker")
    );
}

#[test]
fn capture_limits_retain_partial_output_and_title() {
    let server = TmuxTestServer::new().unwrap();
    let pane = first_pane(&server).unwrap();
    pane.submit("printf '\\ncapture-boundary-marker\\n'")
        .unwrap();
    wait_for_capture(&pane, "\ncapture-boundary-marker\n").unwrap();
    pane.set_title("limit title").unwrap();
    let complete = pane.capture(CaptureOptions::default()).unwrap();
    assert!(!complete.is_empty());

    let exact = pane
        .capture(CaptureOptions {
            max_bytes: Some(complete.len()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(exact, complete);

    for max in [0, complete.len() - 1] {
        let error = pane
            .capture(CaptureOptions {
                max_bytes: Some(max),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(error.root_cause(), Error::OutputLimit));
        assert_eq!(error.capture_result().unwrap().output, complete[..max]);
    }

    let error = pane
        .capture_with_title(CaptureOptions {
            max_bytes: Some(0),
            omit_title: true,
            ..Default::default()
        })
        .unwrap_err();
    assert!(matches!(error.root_cause(), Error::OutputLimit));
    let partial = error.capture_result().unwrap();
    assert_eq!(partial.title, "limit title");
    assert!(partial.output.is_empty());

    let error = pane
        .capture(CaptureOptions {
            max_bytes: Some(server.server().limits().output_bytes + 1),
            ..Default::default()
        })
        .unwrap_err();
    assert!(matches!(error.root_cause(), Error::InvalidArgument(_)));
}

#[test]
fn environment_list_keeps_embedded_newlines() {
    let server = TmuxTestServer::new().unwrap();
    let env = server.global_environment();
    env.set("RSTMUX_MULTILINE", "a\nFORGED=1 \"$q\"").unwrap();
    let list = env.list().unwrap();
    assert_eq!(
        list.iter()
            .find(|entry| return entry.name == "RSTMUX_MULTILINE")
            .unwrap()
            .value
            .value
            .as_deref(),
        Some("a\nFORGED=1 \"$q\"")
    );
    assert!(!list.iter().any(|entry| return entry.name == "FORGED"));

    // Exported shell functions put names that are not shell identifiers in the environment.
    server
        .run(&Command::with_args("set-environment", &["-g", "BASH_FUNC_x%%", "() { :; }"]).unwrap())
        .unwrap();

    let list = env.list().unwrap();
    assert_eq!(
        list.iter()
            .find(|entry| return entry.name == "BASH_FUNC_x%%")
            .unwrap()
            .value
            .value
            .as_deref(),
        Some("() { :; }")
    );
}

#[test]
fn option_listings_are_decoded_like_get() {
    let server = TmuxTestServer::new().unwrap();
    let options = server.global_session_options();
    options.set_user("@rstmux-list", "a \"b\" ~/c").unwrap();
    let listed = options
        .list_with(ListOptionOptions::default())
        .unwrap()
        .into_iter()
        .find(|entry| return entry.name == "@rstmux-list")
        .unwrap();
    assert_eq!(listed.value.as_deref(), Some("a \"b\" ~/c"));
    assert_eq!(
        options.user("@rstmux-list").unwrap().effective.as_deref(),
        Some(OsStr::new("a \"b\" ~/c"))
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
fn renumber_windows_targets_only_its_session() {
    let server = TmuxTestServer::new().unwrap();
    let target = server.require_session("fixture").unwrap();
    let other = server
        .new_session(NewSessionOptions::default().name("other"))
        .unwrap();

    target
        .new_window(NewWindowOptions {
            index: Some(9),
            ..Default::default()
        })
        .unwrap();

    other
        .new_window(NewWindowOptions {
            index: Some(7),
            ..Default::default()
        })
        .unwrap();

    target.renumber_windows().unwrap();
    let mut indices: Vec<_> = target
        .windows()
        .unwrap()
        .iter()
        .map(|w| return w.index)
        .collect();
    indices.sort_unstable();
    assert_eq!(indices, vec![0, 1]);
    assert!(other.windows().unwrap().iter().any(|w| return w.index == 7));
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
        .open_control(session.id(), ControlOptions::default())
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
        .open_control(
            session.id(),
            ControlOptions {
                pane_output: true,
                ..ControlOptions::default()
            },
        )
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
    let conn = server
        .open_control(session.id(), ControlOptions::default())
        .unwrap();
    let slow = conn
        .events(EventOptions {
            max_count: 1,
            ..Default::default()
        })
        .unwrap();

    session
        .new_window(NewWindowOptions::default().name("first"))
        .unwrap();
    session
        .new_window(NewWindowOptions::default().name("second"))
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    while !slow.events_lost() && Instant::now() < deadline {
        thread::yield_now();
    }
    assert!(
        slow.events_lost(),
        "window notifications did not overflow the subscriber"
    );

    let start = Instant::now();
    let result = conn
        .send_command(&Command::with_args("display-message", &["-p", "alive"]).unwrap())
        .unwrap();
    assert_eq!(result.stdout, b"alive\n");
    assert!(start.elapsed() < Duration::from_secs(2));
    conn.close().unwrap();
}

#[test]
fn stderr_is_redacted_from_error_display() {
    let server = TmuxTestServer::new().unwrap();
    let secret = "super-secret-token-12345";
    let err = server
        .global_session_options()
        .set_with(
            "pane-base-index",
            SetOptionOptions {
                value: Some(secret.into()),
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
        err.stderr().is_some_and(|s| return s
            .windows(secret.len())
            .any(|part| return part == secret.as_bytes())),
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
        .open_control(session.id(), ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    // While client is connected, guarded actions succeed
    client.refresh(RefreshOptions::default()).unwrap();

    // The generation-bound handle cannot dispatch after its connection closes.
    conn.close().unwrap();

    let err = client.detach().unwrap_err();
    assert!(
        matches!(
            err.control_failure().map(|failure| return failure.kind()),
            Some(rstmux::ControlFailureKind::Closed)
        ),
        "expected closed connection, got: {err:?}"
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
        .open_control(session.id(), ControlOptions::default())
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
fn batched_read_and_raw_records_share_the_verified_daemon() {
    let fixture = TmuxTestServer::new().unwrap();
    let server = fixture.server();
    let result = server
        .read(rstmux::ReadRequest {
            sessions: Some(rstmux::QueryOptions::default()),
            windows: Some(rstmux::QueryOptions::default()),
            panes: Some(rstmux::QueryOptions::default()),
            clients: Some(rstmux::QueryOptions::default()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.server.identity, server.probe().unwrap().identity);
    assert!(
        result
            .sessions
            .unwrap()
            .iter()
            .any(|s| return s.name == "fixture")
    );
    assert!(!result.windows.unwrap().is_empty());
    assert!(!result.links.unwrap().is_empty());
    assert!(!result.panes.unwrap().is_empty());
    assert!(result.clients.unwrap().is_empty());

    let records = server
        .query_records(rstmux::RecordQuery {
            kind: rstmux::ObjectKind::Session,
            fields: vec!["session_id".to_string(), "session_name".to_string()],
            filter: Some("#{==:#{session_name},fixture}".to_string()),
        })
        .unwrap();
    assert_eq!(records.identity, server.probe().unwrap().identity);
    assert_eq!(records.rows.len(), 1);
    assert_eq!(records.rows[0]["session_name"], b"fixture");
    let only_sessions = server
        .read(rstmux::ReadRequest {
            sessions: Some(rstmux::QueryOptions::default()),
            ..Default::default()
        })
        .unwrap();
    assert!(only_sessions.sessions.is_some());
    assert!(only_sessions.panes.is_none());
    assert!(
        server
            .query_records(rstmux::RecordQuery {
                kind: rstmux::ObjectKind::Pane,
                fields: vec!["pane_id}; run-shell".to_string()],
                filter: None,
            })
            .is_err()
    );
    assert!(
        server
            .query_records(rstmux::RecordQuery {
                kind: rstmux::ObjectKind::WindowLink,
                fields: vec!["window_id".to_string()],
                filter: None,
            })
            .is_err()
    );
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
