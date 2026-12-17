//! API contract tests covering handle equality, hashing, identifier syntax validation,
//! error classification, `ObjectKind` metadata, server probe identity, and query formatting.

use std::collections::HashSet;
use std::path::PathBuf;

use rstmux::create::NewSessionOptions;
use rstmux::error::{Effect, Error, ObjectKind};
use rstmux::handles::{ClientName, Pane, PaneId, SessionId, WindowId};
use rstmux::input::CaptureOptions;
use rstmux::query::QueryOptions;
use rstmux::server::ServerIdentity;
use rstmux::testing::TmuxTestServer;

/// Probes an active tmux test server daemon and verifies that identity fields
/// (PID, start time, socket path, version) and raw metadata are populated.
#[test]
fn test_server_probe_identity() {
    let server = TmuxTestServer::new().unwrap();
    let probe = server.server().probe().unwrap();

    assert!(probe.identity.pid > 0, "expected daemon PID > 0");
    assert!(
        probe.identity.start_time > 0,
        "expected daemon start time > 0"
    );
    assert!(
        !probe.identity.socket_path.as_os_str().is_empty(),
        "expected non-empty socket path"
    );
    assert!(
        !probe.identity.version.is_empty(),
        "expected non-empty version"
    );
    assert_eq!(probe.version.raw, probe.identity.version);
}

/// Verifies that `ServerIdentity` implements equality, cloning, and hashing semantics
/// so it can be reliably used in sets and map keys.
#[test]
fn test_server_identity_equality_and_hashing() {
    let id1 = ServerIdentity {
        pid: 1234,
        start_time: 1_700_000_000,
        socket_path: PathBuf::from("/tmp/tmux-1000/default"),
        version: "3.4".to_string(),
    };
    let id2 = id1.clone();
    let id3 = ServerIdentity {
        pid: 1235,
        ..id1.clone()
    };

    assert_eq!(id1, id2);
    assert_ne!(id1, id3);

    let mut set = HashSet::new();
    set.insert(id1.clone());
    set.insert(id2);
    assert_eq!(
        set.len(),
        1,
        "identical ServerIdentity must deduplicate in set"
    );
    assert!(set.contains(&id1));
    assert!(!set.contains(&id3));
}

/// Tests canonical session ID syntax parsing, validation rules (no leading zeroes unless $0),
/// display formatting, and Deref to str.
#[test]
fn test_session_id_validation_and_equality() {
    assert!(SessionId::is_valid("$0"));
    assert!(SessionId::is_valid("$1"));
    assert!(SessionId::is_valid("$42"));
    assert!(SessionId::is_valid("$99999"));

    assert!(!SessionId::is_valid("$01"), "leading zero not allowed");
    assert!(!SessionId::is_valid("$"), "bare prefix not allowed");
    assert!(!SessionId::is_valid("0"), "missing $ prefix not allowed");
    assert!(!SessionId::is_valid("$-1"), "negative number not allowed");
    assert!(!SessionId::is_valid(""), "empty string not allowed");

    let sid1 = SessionId::new("$42").unwrap();
    let sid2 = SessionId::new("$42").unwrap();
    let sid3 = SessionId::new("$0").unwrap();

    assert_eq!(sid1, sid2);
    assert_ne!(sid1, sid3);
    assert_eq!(sid1.as_str(), "$42");
    assert_eq!(sid1.as_ref(), "$42");
    assert_eq!(format!("{sid1}"), "$42");

    let err = SessionId::new("$02").unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Tests canonical window ID syntax parsing, validation rules (no leading zeroes unless @0),
/// display formatting, and Deref to str.
#[test]
fn test_window_id_validation_and_equality() {
    assert!(WindowId::is_valid("@0"));
    assert!(WindowId::is_valid("@12"));
    assert!(WindowId::is_valid("@100"));
    assert!(!WindowId::is_valid("@02"), "leading zero not allowed");
    assert!(!WindowId::is_valid("@"), "bare prefix not allowed");
    assert!(!WindowId::is_valid("12"), "missing @ prefix not allowed");
    assert!(!WindowId::is_valid(""), "empty string not allowed");

    let wid1 = WindowId::new("@12").unwrap();
    let wid2 = WindowId::new("@12").unwrap();
    let wid3 = WindowId::new("@0").unwrap();

    assert_eq!(wid1, wid2);
    assert_ne!(wid1, wid3);
    assert_eq!(wid1.as_str(), "@12");
    assert_eq!(wid1.as_ref(), "@12");
    assert_eq!(format!("{wid1}"), "@12");

    let err = WindowId::new("@bad").unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Tests canonical pane ID syntax parsing, validation rules (no leading zeroes unless %0),
/// display formatting, and Deref to str.
#[test]
fn test_pane_id_validation_and_equality() {
    assert!(PaneId::is_valid("%0"));
    assert!(PaneId::is_valid("%99"));
    assert!(PaneId::is_valid("%1001"));
    assert!(!PaneId::is_valid("%099"), "leading zero not allowed");
    assert!(!PaneId::is_valid("%"), "bare prefix not allowed");
    assert!(!PaneId::is_valid("99"), "missing % prefix not allowed");
    assert!(!PaneId::is_valid(""), "empty string not allowed");

    let pid1 = PaneId::new("%99").unwrap();
    let pid2 = PaneId::new("%99").unwrap();
    let pid3 = PaneId::new("%0").unwrap();

    assert_eq!(pid1, pid2);
    assert_ne!(pid1, pid3);
    assert_eq!(pid1.as_str(), "%99");
    assert_eq!(pid1.as_ref(), "%99");
    assert_eq!(format!("{pid1}"), "%99");

    let err = PaneId::new("%01").unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Tests client terminal identifier parsing and validation, rejecting empty names or names
/// containing embedded NUL or newline control characters.
#[test]
fn test_client_name_validation_and_equality() {
    assert!(ClientName::is_valid("/dev/pts/1"));
    assert!(ClientName::is_valid("client-0"));

    assert!(!ClientName::is_valid(""), "empty name not allowed");
    assert!(
        !ClientName::is_valid("client\0name"),
        "embedded NUL not allowed"
    );
    assert!(!ClientName::is_valid("client\nname"), "newline not allowed");
    assert!(
        !ClientName::is_valid("client\rname"),
        "carriage return not allowed"
    );

    let c1 = ClientName::new("/dev/pts/1").unwrap();
    let c2 = ClientName::new("/dev/pts/1").unwrap();
    let c3 = ClientName::new("/dev/pts/2").unwrap();

    assert_eq!(c1, c2);
    assert_ne!(c1, c3);
    assert_eq!(c1.as_str(), "/dev/pts/1");
    assert_eq!(c1.as_ref(), "/dev/pts/1");
    assert_eq!(format!("{c1}"), "/dev/pts/1");

    let err = ClientName::new("").unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Verifies `ObjectKind` enum variants, their string display representation, and hashing.
#[test]
fn test_object_kind_display_and_properties() {
    let kinds = [
        (ObjectKind::Session, "session"),
        (ObjectKind::Window, "window"),
        (ObjectKind::Pane, "pane"),
        (ObjectKind::Client, "client"),
        (ObjectKind::WindowLink, "window-link"),
    ];

    let mut set = HashSet::new();
    for (kind, expected_display) in kinds {
        assert_eq!(format!("{kind}"), expected_display);
        set.insert(kind);
    }

    assert_eq!(
        set.len(),
        5,
        "all 5 ObjectKind variants must be distinct in a set"
    );
}

/// Verifies display formatting and classification of error enum variants.
#[test]
fn test_error_display_and_classification() {
    let err_not_inside = Error::NotInsideTmux;
    assert_eq!(format!("{err_not_inside}"), "not inside tmux");

    let err_no_server = Error::NoServer;
    assert_eq!(format!("{err_no_server}"), "no server on selected endpoint");

    let err_not_found = Error::NotFound("target $99".to_string());
    assert!(format!("{err_not_found}").contains("target $99"));

    let err_invalid_handle = Error::InvalidHandle("stale".to_string());
    assert!(format!("{err_invalid_handle}").contains("stale"));

    let err_invalid_arg = Error::InvalidArgument("out of range".to_string());
    assert!(format!("{err_invalid_arg}").contains("out of range"));

    let err_server_changed = Error::ServerChanged;
    assert_eq!(format!("{err_server_changed}"), "daemon identity changed");

    let err_unsupported = Error::Unsupported("flag -Z".to_string());
    assert!(format!("{err_unsupported}").contains("flag -Z"));

    let err_out_limit = Error::OutputLimit;
    assert_eq!(format!("{err_out_limit}"), "output byte limit exceeded");

    let err_in_limit = Error::InputLimit;
    assert_eq!(format!("{err_in_limit}"), "input byte limit exceeded");

    let err_timeout = Error::Timeout;
    assert_eq!(format!("{err_timeout}"), "timed out");

    let err_invalid_name = Error::InvalidName {
        kind: "session",
        value: "bad:name".to_string(),
    };
    assert_eq!(
        format!("{err_invalid_name}"),
        "invalid session name: \"bad:name\""
    );
}

/// Verifies that querying a non-existent session returns `Error::NotFound` without mutating state.
#[test]
fn test_missing_object_lookup_error() {
    let server = TmuxTestServer::new().unwrap();
    let res = server.require_session("$99999");
    assert!(
        matches!(res, Err(Error::NotFound(_))),
        "expected NotFound error looking up nonexistent session"
    );
}

/// Verifies that attempting to create or rename a session with invalid characters (colons or periods)
/// is rejected immediately as an `InvalidArgument` error before reaching tmux.
#[test]
fn test_invalid_session_name_error() {
    let server = TmuxTestServer::new().unwrap();

    let res = server.new_session(NewSessionOptions::default().name("bad:colon"));
    let err = res.unwrap_err();
    assert!(
        matches!(err.root_cause(), Error::InvalidArgument(_)),
        "expected InvalidArgument for name with colon, got: {err:?}"
    );
    assert_eq!(err.effect(), Effect::NotSent);

    let res2 = server.new_session(NewSessionOptions::default().name("bad.period"));
    let err2 = res2.unwrap_err();
    assert!(
        matches!(err2.root_cause(), Error::InvalidArgument(_)),
        "expected InvalidArgument for name with period, got: {err2:?}"
    );
    assert_eq!(err2.effect(), Effect::NotSent);

    let sess = server.require_session("fixture").unwrap();
    let res3 = sess.rename("bad:name");
    assert!(
        matches!(res3, Err(Error::InvalidArgument(_))),
        "expected InvalidArgument for rename with colon"
    );

    for name in ["", "bad\\slash", "bad\nline", "bad\u{7f}name"] {
        let error = server
            .new_session(NewSessionOptions::default().name(name))
            .unwrap_err();
        assert!(matches!(error.root_cause(), Error::InvalidArgument(_)));
        assert_eq!(error.effect(), Effect::NotSent);
        assert!(matches!(sess.rename(name), Err(Error::InvalidArgument(_))));
        let control = server.open_control_new_session(rstmux::ControlNewSessionOptions {
            name: Some(name.to_string()),
            ..Default::default()
        });
        assert!(matches!(control, Err(Error::InvalidArgument(_))));
    }
}

/// Queries window metadata and link info in an active session, verifying that window names
/// and link indices are correctly parsed.
#[test]
fn test_window_infos_and_link_names() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let links = sess.windows().unwrap();
    assert!(!links.is_empty(), "expected at least one window link");

    let first = &links[0];
    assert_eq!(first.session_id, *sess.id());
    assert!(
        !first.window_name.is_empty(),
        "window name must not be empty"
    );
    assert!(first.active, "fixture window should be active");

    let win_handle = first
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    assert_eq!(win_handle.name().unwrap(), first.window_name);
}

#[test]
fn observation_handles_reject_foreign_endpoints_and_bound_identities() {
    let first = TmuxTestServer::new().unwrap();
    let second = TmuxTestServer::new().unwrap();
    let snapshot = first.server().snapshot().unwrap();
    let pane = &snapshot.panes()[0];
    let session = &snapshot.sessions()[0];
    let window = &snapshot.windows()[0];
    let link = &snapshot.links()[0];
    let foreign = second.server().clone();

    assert!(matches!(
        pane.handle(foreign.clone()),
        Err(Error::ServerChanged)
    ));
    assert!(matches!(
        session.handle(foreign.clone()),
        Err(Error::ServerChanged)
    ));
    assert!(matches!(
        window.handle(foreign.clone()),
        Err(Error::ServerChanged)
    ));
    assert!(matches!(
        link.handle(foreign.clone()),
        Err(Error::ServerChanged)
    ));
    assert!(snapshot.resolve_pane(&pane.id, &foreign).is_none());
    assert!(
        snapshot
            .resolve_link(&link.session_id, link.index, &foreign)
            .is_none()
    );

    let mut other_identity = pane.identity().clone();
    other_identity.pid = other_identity.pid.saturating_add(1);
    let wrong_binding = first.server().with_bound_identity(other_identity);
    assert!(matches!(
        pane.handle(wrong_binding.clone()),
        Err(Error::ServerChanged)
    ));
    assert!(
        snapshot
            .resolve_session(&session.id, &wrong_binding)
            .is_none()
    );
}

/// Queries server panes and validates that parent session and window metadata
/// (`session_id`, `session_name`, `window_name`, `window_index`) are populated on `PaneInfo`.
#[test]
fn test_pane_info_parent_metadata() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let panes = server.panes().unwrap();

    assert!(!panes.is_empty(), "expected at least one pane on server");
    let p = panes
        .iter()
        .find(|p| return p.session_id.as_ref() == Some(sess.id()))
        .expect("expected pane belonging to fixture session");

    assert_eq!(p.session_name.as_deref(), Some("fixture"));
    assert!(p.window_name.is_some(), "expected populated window name");
    assert!(p.window_index.is_some(), "expected populated window index");
    assert!(p.width > 0 && p.height > 0, "expected non-zero dimensions");
}

/// Queries server panes with extra query fields and verifies that the unparsed values
/// are captured in `PaneInfo.raw`.
#[test]
fn test_info_with_extra_fields() {
    let server = TmuxTestServer::new().unwrap();
    let opts = QueryOptions {
        filter: None,
        extra_fields: vec!["window_activity".to_string(), "pane_pid".to_string()],
    };

    let panes = server.panes_with(&opts).unwrap();
    assert!(!panes.is_empty());

    let p = &panes[0];
    assert!(
        p.raw.contains_key("window_activity"),
        "expected raw map to contain window_activity"
    );
    assert!(
        p.raw.contains_key("pane_pid"),
        "expected raw map to contain pane_pid"
    );
}

/// Verifies that constructing a `Pane` handle directly from an unprobed pane ID
/// successfully executes capture operations with results matching an inspected handle.
#[test]
fn test_unprobed_pane_handle_capture() {
    let server = TmuxTestServer::new().unwrap();
    let panes = server.panes().unwrap();
    assert!(!panes.is_empty());

    let inspected_pane = panes[0].handle(server.server().clone()).unwrap();
    let direct_pane = Pane::from_id(server.server().clone(), panes[0].id.clone()).unwrap();

    let output_inspected = inspected_pane.capture(CaptureOptions::default()).unwrap();
    let output_direct = direct_pane.capture(CaptureOptions::default()).unwrap();

    assert_eq!(
        output_inspected, output_direct,
        "unprobed handle capture should match inspected handle capture"
    );
}

/// Evaluates single and multi-expression tmux format strings against a target session.
#[test]
fn test_server_format_and_format_multi() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let sid_str = sess.id().as_str();

    let evaluated_name = server.format(Some(sid_str), "#{session_name}").unwrap();
    assert_eq!(evaluated_name, b"fixture");

    let evaluated_multi = server
        .format_multi(Some(sid_str), &["#{session_id}", "#{session_name}"])
        .unwrap();
    assert_eq!(evaluated_multi.len(), 2);
    assert_eq!(evaluated_multi[0], sid_str.as_bytes());
    assert_eq!(evaluated_multi[1], b"fixture");
}

/// Tests that format expressions with unbalanced braces cannot break the record wrapper.
#[test]
fn test_format_literal_braces() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pane = session
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap()
        .active_pane()
        .unwrap();
    let pane_id = pane.id().as_str();

    let cases = [
        ("a}b", "a}b".to_string()),
        ("a}}b", "a}}b".to_string()),
        ("#{pane_id}}", format!("{pane_id}}}")),
        ("#{?#{==:a,a},yes,no}}tail", "yes}tail".to_string()),
        ("trailing#", "trailing".to_string()),
        ("##", "#".to_string()),
        ("##}#{pane_id}", format!("#}}{pane_id}")),
        ("##{text}", "#{text}".to_string()),
        ("a#}b", "a}b".to_string()),
        ("{text},é}", "{text},é}".to_string()),
        ("prefix#{", "prefix".to_string()),
    ];
    for (expression, expected) in cases {
        let value = pane.format(expression).unwrap();
        assert_eq!(
            String::from_utf8(value).unwrap(),
            expected,
            "{expression:?}"
        );
    }

    let values = session
        .format_multi(&["a}b", "#{session_name}}", "tail"])
        .unwrap();
    assert_eq!(
        values,
        [b"a}b".to_vec(), b"fixture}".to_vec(), b"tail".to_vec()]
    );
}
