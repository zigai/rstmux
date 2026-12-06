//! Behavioral tests for ordered typed mutation batches.

use rstmux::Error;
use rstmux::buffers::BufferRef;
use rstmux::control::ControlOptions;
use rstmux::create::RespawnOptions;
use rstmux::read::{EnvironmentReadTarget, OptionReadTarget};
use rstmux::testing::TmuxTestServer;
use std::{fs, thread};

#[test]
fn batch_applies_ordered_mutations_and_rejects_bad_final_input() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    fixture
        .batch()
        .rename_session(&session, "first")
        .unwrap()
        .rename_session(&session, "second")
        .unwrap()
        .set_user_option(OptionReadTarget::Session(session.clone()), "@batch", "set")
        .unwrap()
        .set_environment(
            EnvironmentReadTarget::Session(session.clone()),
            "BATCH_TEST",
            "value",
        )
        .unwrap()
        .run()
        .unwrap();
    assert_eq!(session.info().unwrap().name, "second");
    assert_eq!(
        session
            .options()
            .user("@batch")
            .unwrap()
            .effective
            .as_deref(),
        Some("set")
    );
    assert_eq!(
        session
            .environment()
            .get("BATCH_TEST")
            .unwrap()
            .value
            .as_deref(),
        Some("value")
    );

    let rejected = fixture
        .batch()
        .rename_session(&session, "must-not-apply")
        .unwrap()
        .set_environment(EnvironmentReadTarget::Global, "BAD=NAME", "value");
    assert!(matches!(
        rejected.unwrap_err().root_cause(),
        Error::InvalidArgument(_)
    ));
    assert_eq!(session.info().unwrap().name, "second");
}

#[test]
fn batch_binary_write_preserves_bytes_and_rejects_empty_or_second_write() {
    let fixture = TmuxTestServer::new().unwrap();
    let buffer = BufferRef::name("batch-test").unwrap();

    fixture
        .write_buffer(b"original", Some("batch-test"))
        .unwrap();
    assert!(fixture.batch().write_buffer(&buffer, b"").is_err());
    assert!(
        fixture
            .batch()
            .write_buffer(&buffer, b"one")
            .unwrap()
            .write_buffer(&buffer, b"two")
            .is_err()
    );
    assert_eq!(fixture.read_buffer(Some(&buffer)).unwrap(), b"original");
    fixture
        .batch()
        .write_buffer(&buffer, b"binary\0\xff\n")
        .unwrap()
        .run()
        .unwrap();
    assert_eq!(
        fixture.read_buffer(Some(&buffer)).unwrap(),
        b"binary\0\xff\n"
    );
}

#[test]
fn stale_pane_guard_prevents_prior_mutations() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let window = session
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(fixture.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = window.active_pane().unwrap();
    let observed = pane.info().unwrap();
    pane.respawn(RespawnOptions {
        kill: true,
        ..Default::default()
    })
    .unwrap();

    let error = fixture
        .batch()
        .guard_pane(&observed)
        .unwrap()
        .rename_session(&session, "must-not-apply")
        .unwrap()
        .run()
        .unwrap_err();
    assert!(matches!(error.root_cause(), Error::PaneChanged));
    assert_eq!(session.info().unwrap().name, "fixture");
}

#[test]
fn read_only_client_guard_prevents_prior_mutations() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let connection = fixture
        .open_control(
            session.id(),
            ControlOptions {
                client_flags: vec!["read-only".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
    let bound = connection.subprocess_server();
    let client = bound
        .clients()
        .unwrap()
        .into_iter()
        .find(|client| return client.name == connection.client_info().unwrap().name)
        .unwrap();
    let bound_session = bound.require_session("fixture").unwrap();
    let error = bound
        .batch()
        .guard_client_writable(&client)
        .unwrap()
        .rename_session(&bound_session, "must-not-apply")
        .unwrap()
        .run()
        .unwrap_err();
    assert!(matches!(error.root_cause(), Error::ClientChanged));
    assert_eq!(session.info().unwrap().name, "fixture");
    connection.close().unwrap();
}

#[test]
fn rejected_later_command_does_not_roll_back_earlier_mutation() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let missing = BufferRef::name("nonexistent-batch-buffer").unwrap();
    let result = fixture
        .batch()
        .rename_session(&session, "renamed")
        .unwrap()
        .delete_buffer(&missing)
        .unwrap()
        .run();
    assert!(result.is_err());
    assert_eq!(session.info().unwrap().name, "renamed");
}

#[test]
fn binary_load_completes_before_following_command() {
    let fixture = TmuxTestServer::new().unwrap();
    let buffer = BufferRef::name("batch-load-delete").unwrap();
    fixture
        .batch()
        .write_buffer(&buffer, b"binary\0\xff")
        .unwrap()
        .delete_buffer(&buffer)
        .unwrap()
        .run()
        .unwrap();
    assert!(fixture.read_buffer(Some(&buffer)).is_err());
}

#[test]
fn binary_load_followed_by_paste_delivers_exact_bytes() {
    use rstmux::buffers::PasteOptions;
    use std::time::{Duration, Instant};

    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let pane = session
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(fixture.server().clone())
        .unwrap()
        .window()
        .unwrap()
        .active_pane()
        .unwrap();
    let dir = tempfile::Builder::new()
        .prefix("batch-")
        .tempdir_in(session.info().unwrap().path)
        .unwrap();
    let ready = dir.path().join("ready");
    let output = dir.path().join("output");
    pane.submit(&format!(
        "exec /bin/sh -c 'stty raw -echo; : > \"$1\"; exec dd bs=1 count=5 of=\"$2\" 2>/dev/null' sh '{}' '{}'",
        ready.display(), output.display()
    )).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready.exists() {
        assert!(Instant::now() < deadline, "pane did not enter raw mode");
        thread::yield_now();
    }

    let buffer = BufferRef::name("binary-paste").unwrap();
    fixture
        .batch()
        .write_buffer(&buffer, b"abCD\n")
        .unwrap()
        .paste_buffer(
            &pane,
            &buffer,
            PasteOptions {
                replace_escapes: true,
                ..Default::default()
            },
        )
        .unwrap()
        .run()
        .unwrap();

    loop {
        if let Ok(bytes) = fs::read(&output)
            && bytes.len() == 5
        {
            assert_eq!(bytes, b"abCD\n");
            break;
        }
        assert!(Instant::now() < deadline, "pane did not receive paste");
        thread::yield_now();
    }
}
