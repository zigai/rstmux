//! Multi-pane capture preserves order, provenance and pane-local errors.

use rstmux::buffers::BufferRef;
use rstmux::input::CaptureOptions;
use rstmux::testing::TmuxTestServer;
use rstmux::{Error, Pane};
use std::slice;
use std::thread::yield_now;
use std::time::{Duration, Instant};

fn pane(fixture: &TmuxTestServer) -> rstmux::Result<Pane> {
    let session = fixture.require_session("fixture")?;
    let windows = session.windows()?;
    let window = windows
        .first()
        .ok_or_else(|| return Error::Inconsistent("fixture session has no window".to_string()))?;
    return window
        .handle(fixture.server().clone())?
        .window()?
        .active_pane();
}

fn ready(pane: &Pane) -> rstmux::Result<()> {
    pane.submit("unset PROMPT_COMMAND; PS1=; printf '\\n%s\\n' rstmux_capture_ready")?;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let output = pane.capture(CaptureOptions::default())?;
        if output
            .windows(b"\nrstmux_capture_ready\n".len())
            .any(|part| return part == b"\nrstmux_capture_ready\n")
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Error::Inconsistent(
                "pane shell did not become ready".to_string(),
            ));
        }
        yield_now();
    }
}

#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates fixture setup errors"
)]
#[test]
fn ordered_duplicates_and_missing_panes_keep_successful_results() -> rstmux::Result<()> {
    let fixture = TmuxTestServer::new().unwrap();
    let first = pane(&fixture)?;
    let second = first.split(Default::default()).unwrap();
    let missing = first.split(Default::default()).unwrap();
    ready(&first)?;
    ready(&second)?;

    first.set_title("first Ω TRST-CAPTURE-1:body").unwrap();
    let title = "first Ω\nTRST-CAPTURE-1:body";
    let command =
        rstmux::Command::with_args("select-pane", &["-t", first.id().as_str(), "-T", title])
            .unwrap();
    assert_eq!(fixture.run(&command).unwrap().exit_code, Some(0));
    let query = rstmux::Command::with_args(
        "display-message",
        &["-p", "-t", first.id().as_str(), "#{pane_title}"],
    )
    .unwrap();
    let expected = first.info().unwrap().title;
    assert_eq!(
        fixture.run(&query).unwrap().stdout,
        format!("{expected}\n").as_bytes()
    );
    assert_eq!(first.format("#{pane_title}").unwrap(), expected.as_bytes());
    second.set_title("second title").unwrap();

    missing.kill().unwrap();
    let captures = fixture
        .capture_panes(
            &[
                first.clone(),
                missing.clone(),
                second.clone(),
                first.clone(),
            ],
            CaptureOptions::default(),
        )
        .unwrap();
    assert_eq!(
        captures
            .iter()
            .map(|capture| return capture.pane.id())
            .collect::<Vec<_>>(),
        vec![first.id(), missing.id(), second.id(), first.id()]
    );
    assert_eq!(captures[0].result.title, expected);
    assert!(matches!(
        captures[1].error.as_ref().unwrap().root_cause(),
        Error::NotFound(_)
    ));
    assert_eq!(captures[2].result.title, "second title");
    assert!(captures[0].error.is_none());
    assert!(captures[2].error.is_none());
    assert_eq!(captures[0].result, captures[3].result);
    return Ok(());
}

#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates fixture setup errors"
)]
#[test]
fn output_limits_are_local_and_titles_can_be_omitted() -> rstmux::Result<()> {
    let fixture = TmuxTestServer::new().unwrap();
    let first = pane(&fixture)?;
    let second = first.split(Default::default()).unwrap();
    ready(&first)?;
    ready(&second)?;

    first.set_title("limit title").unwrap();
    let complete = fixture
        .capture_panes(slice::from_ref(&first), CaptureOptions::default())
        .unwrap();
    let bytes = &complete[0].result.output;
    assert!(!bytes.is_empty());
    for max in [0, bytes.len() - 1, bytes.len()] {
        let captured = fixture
            .capture_panes(
                &[first.clone(), second.clone()],
                CaptureOptions {
                    max_bytes: Some(max),
                    omit_title: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(captured[0].result.output, bytes[..max]);
        assert_eq!(captured[0].result.title, "");
        if max < bytes.len() {
            assert!(matches!(
                captured[0].error.as_ref().unwrap().root_cause(),
                Error::OutputLimit
            ));
        } else {
            assert!(captured[0].error.is_none());
        }
    }
    return Ok(());
}

#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates fixture setup errors"
)]
#[test]
fn foreign_panes_and_buffer_destinations_are_rejected_without_mutation() -> rstmux::Result<()> {
    let fixture = TmuxTestServer::new().unwrap();
    let other = TmuxTestServer::new().unwrap();
    let own = pane(&fixture)?;
    let foreign = pane(&other)?;

    fixture
        .write_buffer(b"unchanged", Some("capture-target"))
        .unwrap();
    assert!(
        fixture
            .capture_panes(&[own.clone(), foreign], CaptureOptions::default())
            .is_err()
    );
    assert!(
        fixture
            .capture_panes(
                &[own],
                CaptureOptions {
                    buffer: Some("capture-target".to_string()),
                    ..Default::default()
                }
            )
            .is_err()
    );
    let excessive = CaptureOptions {
        max_bytes: Some(fixture.limits().output_bytes + 1),
        ..Default::default()
    };
    assert!(matches!(
        fixture
            .capture_panes(&[pane(&fixture)?], excessive)
            .unwrap_err()
            .root_cause(),
        Error::InvalidArgument(_)
    ));
    let buffer = BufferRef::name("capture-target").unwrap();
    assert_eq!(fixture.read_buffer(Some(&buffer)).unwrap(), b"unchanged");
    assert!(
        fixture
            .capture_panes(&[], CaptureOptions::default())
            .unwrap()
            .is_empty()
    );
    return Ok(());
}

#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates fixture setup errors"
)]
#[test]
fn enough_duplicate_panes_cross_chunk_boundaries_in_order() -> rstmux::Result<()> {
    let fixture = TmuxTestServer::new().unwrap();
    let first = pane(&fixture)?;
    ready(&first)?;
    first.set_title("chunk boundary").unwrap();
    let panes = vec![first; 80];
    let captures = fixture
        .capture_panes(&panes, CaptureOptions::default())
        .unwrap();
    assert_eq!(captures.len(), panes.len());

    for capture in captures {
        assert_eq!(capture.result.title, "chunk boundary");
        assert!(capture.error.is_none());
    }
    return Ok(());
}
