//! Combined reads preserve section ordering, absence, daemon provenance, and retry budgets.

use std::env::var_os;
use std::ffi::OsStr;
use std::fs::{Permissions, read, set_permissions, write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use rstmux::environment::ListEnvironmentOptions;
use rstmux::testing::TmuxTestServer;
use rstmux::{
    EnvironmentReadRequest, EnvironmentReadTarget, ObjectKind, OptionReadRequest, OptionReadTarget,
    QueryOptions, ReadRequest, RecordQuery,
};

#[test]
fn mixed_reads_keep_order_and_absence_distinct() {
    let fixture = TmuxTestServer::new().unwrap();
    let server = fixture.server();
    server.options().set_user("@empty", "").unwrap();
    server
        .global_environment()
        .set("RSTMUX_READ_VALUE", "first\nsecond")
        .unwrap();
    server.write_buffer(b"abc", Some("read-buffer")).unwrap();
    let projection = RecordQuery {
        kind: ObjectKind::Session,
        fields: vec!["session_name".into()],
        filter: None,
    };
    let result = server
        .read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            buffers: true,
            records: vec![projection.clone(), projection],
            server_user_options: vec!["@empty".into(), "@missing".into(), "@empty".into()],
            options: vec![OptionReadRequest {
                target: OptionReadTarget::Server,
                name: "@empty".into(),
            }],
            environments: vec![EnvironmentReadRequest {
                target: EnvironmentReadTarget::Global,
                options: ListEnvironmentOptions::default(),
            }],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.records[0].rows, result.records[1].rows);
    assert_eq!(
        result.server_user_options["@empty"].as_deref(),
        Some(OsStr::new(""))
    );
    assert_eq!(result.server_user_options["@missing"], None);
    assert_eq!(result.options[0].effective.as_deref(), Some(OsStr::new("")));
    assert!(
        result
            .buffers
            .unwrap()
            .iter()
            .any(|buffer| return buffer.name == "read-buffer" && buffer.size == 3)
    );
    assert!(
        result.environments[0]
            .iter()
            .any(|entry| return entry.name == "RSTMUX_READ_VALUE"
                && entry.value.value.as_deref() == Some("first\nsecond"))
    );
}

#[test]
fn many_projections_remain_ordered_across_chunks() {
    let fixture = TmuxTestServer::new().unwrap();
    let server = fixture.server();
    let query = RecordQuery {
        kind: ObjectKind::Session,
        fields: vec![
            "session_id".into(),
            "session_name".into(),
            "session_created".into(),
            "session_activity".into(),
            "session_path".into(),
            "session_windows".into(),
            "session_attached".into(),
            "session_group".into(),
            "session_width".into(),
            "session_height".into(),
        ],
        filter: None,
    };
    let result = server
        .read(ReadRequest {
            records: vec![query; 50],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.records.len(), 50);

    for record in &result.records {
        assert_eq!(record.rows, result.records[0].rows);
    }
}

#[test]
fn control_rejects_mixed_raw_reads_but_accepts_records() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let connection = fixture
        .open_control(session.id(), Default::default())
        .unwrap();
    let server = connection.server();
    let records = server
        .read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(records.sessions.unwrap()[0].name, "fixture");
    let error = server
        .read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            environments: vec![EnvironmentReadRequest {
                target: EnvironmentReadTarget::Global,
                options: Default::default(),
            }],
            ..Default::default()
        })
        .unwrap_err();
    assert!(matches!(
        error.root_cause(),
        rstmux::Error::TransportUnsupported(_)
    ));
    connection.close().unwrap();
}

#[test]
fn empty_request_is_rejected_and_empty_list_is_present() {
    let fixture = TmuxTestServer::new().unwrap();
    let server = fixture.server();
    assert!(matches!(
        server
            .read(ReadRequest::default())
            .unwrap_err()
            .root_cause(),
        rstmux::Error::InvalidArgument(_)
    ));
    let result = server
        .read(ReadRequest {
            sessions: Some(QueryOptions {
                filter: Some("#{==:1,0}".into()),
                ..Default::default()
            }),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.sessions.unwrap(), Vec::new());
    assert!(result.panes.is_none());
}

#[test]
fn scoped_read_rejects_foreign_observations() {
    let first = TmuxTestServer::new().unwrap();
    let second = TmuxTestServer::new().unwrap();
    let foreign = second.require_session("fixture").unwrap();
    let error = first
        .server()
        .read(ReadRequest {
            options: vec![OptionReadRequest {
                target: OptionReadTarget::Session(foreign),
                name: "@x".into(),
            }],
            ..Default::default()
        })
        .unwrap_err();
    assert!(matches!(error.root_cause(), rstmux::Error::ServerChanged));
}

#[test]
fn torn_record_retry_reports_the_second_process_failure() {
    let cache = PathBuf::from(var_os("HOME").unwrap()).join(".cache");
    let dir = tempfile::Builder::new()
        .prefix("rstmux-read-")
        .tempdir_in(cache)
        .unwrap();
    let script = dir.path().join("tmux");
    let count = dir.path().join("count");
    write(&script, format!("#!/bin/sh\nif [ -e '{}' ]; then printf 'second failure\\n' >&2; exit 1; fi\n: > '{}'\nprintf 'TRST1:'\n", count.display(), count.display())).unwrap();
    set_permissions(&script, Permissions::from_mode(0o700)).unwrap();
    let server = rstmux::Server::new(rstmux::Config::new().binary(script)).unwrap();
    let error = server
        .read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(error.command_result().unwrap().stderr, b"second failure\n");
}

#[test]
fn torn_record_retry_shares_input_budget() {
    let cache = PathBuf::from(var_os("HOME").unwrap()).join(".cache");
    let dir = tempfile::Builder::new()
        .prefix("rstmux-read-")
        .tempdir_in(cache)
        .unwrap();
    let script = dir.path().join("tmux");
    let count = dir.path().join("count");

    write(&script, "#!/bin/sh\nif [ -e count ]; then\n  printf 'retry\\n' >> count\n  printf 'unexpected retry\\n' >&2\n  exit 1\nfi\nprintf 'first\\n' > count\nprintf 'TRST1:'\n").unwrap();
    set_permissions(&script, Permissions::from_mode(0o700)).unwrap();
    let server = rstmux::Server::new(
        rstmux::Config::new()
            .binary(script)
            .dir(dir.path())
            .socket_path(dir.path().join("socket"))
            .limits(rstmux::Limits {
                input_bytes: 12 * 1024,
                ..Default::default()
            }),
    )
    .unwrap();

    // One 8 KiB filter fits the 12 KiB request budget, but sending it twice
    // cannot. The torn first reply must not grant the retry a fresh budget.
    let error = server
        .read(ReadRequest {
            records: vec![RecordQuery {
                kind: ObjectKind::Session,
                fields: vec!["session_id".into()],
                filter: Some("1".repeat(8 * 1024)),
            }],
            ..Default::default()
        })
        .unwrap_err();

    assert!(
        matches!(error.root_cause(), rstmux::Error::InputLimit),
        "{error:?}"
    );
    assert_eq!(read(count).unwrap(), b"first\n");
}

#[test]
fn sessionless_daemon_returns_empty_lists_and_other_sections() {
    let fixture = TmuxTestServer::new().unwrap();
    fixture
        .run(&rstmux::Command::with_args("set-option", &["-s", "exit-empty", "off"]).unwrap())
        .unwrap();
    fixture.require_session("fixture").unwrap().kill().unwrap();
    let result = fixture
        .read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            windows: Some(QueryOptions::default()),
            panes: Some(QueryOptions::default()),
            buffers: true,
            records: vec![RecordQuery {
                kind: ObjectKind::Session,
                fields: vec!["session_id".into()],
                filter: None,
            }],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.sessions.unwrap(), Vec::new());
    assert_eq!(result.windows.unwrap(), Vec::new());
    assert_eq!(result.links.unwrap(), Vec::new());
    assert_eq!(result.panes.unwrap(), Vec::new());
    assert_eq!(result.buffers.unwrap(), Vec::new());
    assert_eq!(result.records[0].rows, Vec::new());
    fixture
        .run(&rstmux::Command::new("kill-server").unwrap())
        .unwrap();
    let error = fixture
        .read(ReadRequest {
            sessions: Some(QueryOptions::default()),
            ..Default::default()
        })
        .unwrap_err();
    assert!(
        matches!(error.root_cause(), rstmux::Error::NoServer),
        "{error:?}"
    );
}

#[test]
fn read_of_many_user_options_returns_each_value() {
    let server = TmuxTestServer::new().unwrap();
    let names = (0..1200)
        .map(|index| return format!("@r{index}"))
        .collect::<Vec<_>>();
    for name in names.iter().step_by(100) {
        server.options().set_user(name, name).unwrap();
    }

    let result = server
        .read(ReadRequest {
            server_user_options: names.clone(),
            ..Default::default()
        })
        .unwrap();

    for (index, name) in names.iter().enumerate() {
        let expected = (index % 100 == 0).then(|| return OsStr::new(name));
        assert_eq!(
            result.server_user_options[name].as_deref(),
            expected,
            "{name}"
        );
    }
}
