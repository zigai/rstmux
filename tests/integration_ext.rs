//! Extended integration tests ported from gotmux.
//!
//! Covers detailed command flags, directional splits, window renaming edge cases,
//! zoom preservation, pane layout manipulation, pane swapping, marks, and process lifecycle.

use std::collections::HashMap;

use rstmux::create::{
    Direction, NewSessionOptions, NewWindowOptions, Program, RespawnOptions, Size, SplitOptions,
    SplitSize,
};
use rstmux::error::Error;
use rstmux::input::CaptureOptions;
use rstmux::layout::{Layout, ResizeDirection};
use rstmux::operations::{JoinOptions, PipeOptions};
use rstmux::testing::TmuxTestServer;

/// Tests horizontal and vertical directional pane splits and verifies window pane counts.
#[test]
fn test_directional_splits_horizontal_vertical() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let windows = sess.windows().unwrap();
    let active_link = windows.iter().find(|w| return w.active).unwrap();
    let win = active_link.handle(server.server().clone()).window();

    let initial_pane = win.active_pane().unwrap();

    // Split horizontally (creates a side-by-side pane)
    let p_horizontal = initial_pane
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    let panes_after_h = win.panes().unwrap();
    assert_eq!(panes_after_h.len(), 2);
    assert_ne!(initial_pane.id(), p_horizontal.id());

    // Split vertically (creates a pane above/below)
    let p_vertical = p_horizontal
        .split(
            SplitOptions::default()
                .direction(Direction::Vertical)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    let panes_after_v = win.panes().unwrap();
    assert_eq!(panes_after_v.len(), 3);
    assert_ne!(p_horizontal.id(), p_vertical.id());
}

/// Tests pane splits with explicit cell dimensions and percentage sizing.
#[test]
fn test_directional_splits_with_size_and_before() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let link = sess
        .new_window(
            NewWindowOptions::default()
                .name("split-size-test")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();
    let win = link.window();
    let p1 = win.active_pane().unwrap();

    // Split with explicit percentage (30%)
    let p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .size(SplitSize::Percent(30))
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    // Split with before flag (-b) and cell count
    let p3 = p2
        .split(SplitOptions {
            direction: Direction::Vertical,
            size: Some(SplitSize::Cells(5)),
            before: true,
            program: Some(Program::exec("/bin/sh", &[] as &[&str])),
            ..Default::default()
        })
        .unwrap();

    let panes = win.panes().unwrap();
    assert_eq!(panes.len(), 3);
    assert!(panes.iter().any(|p| return &p.id == p3.id()));
}

/// Tests pane split with full-span flag (-f) taking the entire window width or height.
#[test]
fn test_split_full_span_flag() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("full-span-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let p1 = win.active_pane().unwrap();

    // Normal horizontal split
    let _p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    // Full-span vertical split spanning the full width
    let p_full = p1
        .split(SplitOptions {
            direction: Direction::Vertical,
            full_span: true,
            program: Some(Program::exec("/bin/sh", &[] as &[&str])),
            ..Default::default()
        })
        .unwrap();

    let panes = win.panes().unwrap();
    assert_eq!(panes.len(), 3);
    assert!(panes.iter().any(|p| return &p.id == p_full.id()));
}

/// Tests pane split with native tmux environment variables.
#[test]
fn test_split_with_environment_variables() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("split-env-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let p1 = win.active_pane().unwrap();

    let mut tmux_env = HashMap::new();
    tmux_env.insert(
        "RSTMUX_SPLIT_VAR".to_string(),
        "custom_split_value".to_string(),
    );

    let p2 = p1
        .split(SplitOptions {
            direction: Direction::Horizontal,
            tmux_env: Some(tmux_env),
            program: Some(Program::exec("/bin/sh", &[] as &[&str])),
            ..Default::default()
        })
        .unwrap();

    assert_ne!(p1.id(), p2.id());
    let panes = win.panes().unwrap();
    assert_eq!(panes.len(), 2);
}

/// Tests window renaming with edge case names: spaces, quotes, and format-like syntax.
#[test]
fn test_window_renaming_edge_cases() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let link = sess
        .new_window(
            NewWindowOptions::default()
                .name("initial-name")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();
    let win = link.window();

    // Rename with spaces
    win.rename("editor and logs").unwrap();
    assert_eq!(win.name().unwrap(), "editor and logs");

    // Rename with format sequences and symbols; should be treated literally
    win.rename("literal;#{pane_id}#[]").unwrap();
    assert_eq!(win.name().unwrap(), "literal;#{pane_id}#[]");

    // Rename with single quotes and special punctuation
    win.rename("test's-window-v1").unwrap();
    assert_eq!(win.name().unwrap(), "test's-window-v1");

    // Empty window name should fail validation
    let err_empty = win.rename("");
    assert!(matches!(err_empty, Err(Error::InvalidArgument(_))));

    // Window name with embedded NUL byte should fail validation
    let err_nul = win.rename("win\0name");
    assert!(matches!(err_nul, Err(Error::InvalidArgument(_))));
}

/// Tests that renaming one window does not affect other windows or session window links.
#[test]
fn test_window_renaming_conflict_and_isolation() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();

    let link1 = sess
        .new_window(
            NewWindowOptions::default()
                .name("win-alpha")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    let link2 = sess
        .new_window(
            NewWindowOptions::default()
                .name("win-beta")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    let w1 = link1.window();
    let w2 = link2.window();

    w1.rename("win-alpha-renamed").unwrap();
    assert_eq!(w1.name().unwrap(), "win-alpha-renamed");
    assert_eq!(w2.name().unwrap(), "win-beta");

    // Both windows should be listed under the session with correct names
    let links = sess.windows().unwrap();
    assert!(
        links
            .iter()
            .any(|l| return l.window_name == "win-alpha-renamed")
    );
    assert!(links.iter().any(|l| return l.window_name == "win-beta"));
}

/// Tests toggling pane zoom and verifying window zoomed state.
#[test]
fn test_zoom_preservation_and_toggle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("zoom-test-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let p1 = win.active_pane().unwrap();
    let _p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    // Verify initial state: not zoomed
    let win_info_initial = server
        .windows()
        .unwrap()
        .into_iter()
        .find(|w| return w.id == *win.id())
        .unwrap();
    assert!(!win_info_initial.zoomed);

    // Zoom pane
    p1.toggle_zoom().unwrap();
    let win_info_zoomed = server
        .windows()
        .unwrap()
        .into_iter()
        .find(|w| return w.id == *win.id())
        .unwrap();
    assert!(win_info_zoomed.zoomed);

    // Unzoom pane
    p1.toggle_zoom().unwrap();
    let win_info_unzoomed = server
        .windows()
        .unwrap()
        .into_iter()
        .find(|w| return w.id == *win.id())
        .unwrap();
    assert!(!win_info_unzoomed.zoomed);
}

/// Tests swapping panes up, down, and with a specific target pane.
#[test]
fn test_pane_swap_lifecycle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("swap-panes-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let p1 = win.active_pane().unwrap();
    let p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    // Swap p2 with previous pane in window
    p2.swap_up().unwrap();

    // Swap p2 with next pane in window
    p2.swap_down().unwrap();

    // Swap p1 explicitly with p2
    p1.swap_with(&p2).unwrap();

    let panes = win.panes().unwrap();
    assert_eq!(panes.len(), 2);
}

/// Tests moving a pane from one window into another window.
#[test]
fn test_pane_move_between_windows() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();

    let link1 = sess
        .new_window(
            NewWindowOptions::default()
                .name("move-src-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();
    let w1 = link1.window();

    let link2 = sess
        .new_window(
            NewWindowOptions::default()
                .name("move-dst-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();
    let w2 = link2.window();

    let p1 = w1.active_pane().unwrap();
    let p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    assert_eq!(w1.panes().unwrap().len(), 2);
    assert_eq!(w2.panes().unwrap().len(), 1);

    let target_pane = w2.active_pane().unwrap();

    // Move p2 from w1 into w2 next to target_pane
    p2.move_to(
        &target_pane,
        JoinOptions {
            direction: Direction::Horizontal,
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(w1.panes().unwrap().len(), 1);
    assert_eq!(w2.panes().unwrap().len(), 2);
}

/// Tests joining a pane into another window with full_span and before flags.
#[test]
fn test_pane_join_with_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();

    let w1 = sess
        .new_window(
            NewWindowOptions::default()
                .name("join-src-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let w2 = sess
        .new_window(
            NewWindowOptions::default()
                .name("join-dst-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let p1 = w1.active_pane().unwrap();
    let p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    let target = w2.active_pane().unwrap();

    // Join p2 into w2 before the target pane with vertical orientation
    p2.join(
        &target,
        JoinOptions {
            direction: Direction::Vertical,
            before: true,
            full_span: false,
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(w1.panes().unwrap().len(), 1);
    assert_eq!(w2.panes().unwrap().len(), 2);
}

/// Tests marking and unmarking a pane.
#[test]
fn test_pane_marks_and_unmarks() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("marks-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let pane = win.active_pane().unwrap();

    // Mark the pane
    pane.mark().unwrap();

    // Unmark the pane
    pane.unmark().unwrap();
}

/// Tests relative pane resizing across all four cardinal directions.
#[test]
fn test_pane_resize_relative_directions() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("resize-rel-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let p1 = win.active_pane().unwrap();
    let p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    // Resize relative directions
    p2.resize_relative(ResizeDirection::Left, 2).unwrap();
    p2.resize_relative(ResizeDirection::Right, 2).unwrap();
    p2.resize_relative(ResizeDirection::Down, 2).unwrap();
    p2.resize_relative(ResizeDirection::Up, 2).unwrap();

    // Resize by zero should fail validation
    let err_zero = p2.resize_relative(ResizeDirection::Down, 0);
    assert!(matches!(err_zero, Err(Error::InvalidArgument(_))));
}

/// Tests layout selection and cycling through next-layout and previous-layout.
#[test]
fn test_window_layout_cycling() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("layout-cycle-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let p1 = win.active_pane().unwrap();
    let _p2 = p1
        .split(
            SplitOptions::default()
                .direction(Direction::Horizontal)
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    // Select explicit layout
    win.select_layout(Layout::EVEN_HORIZONTAL).unwrap();

    // Cycle to next layout
    win.next_layout().unwrap();

    // Cycle back to previous layout
    win.previous_layout().unwrap();

    // Select tiled layout
    win.select_layout(Layout::TILED).unwrap();
}

/// Tests selecting windows and navigating via last-window, next-window, and previous-window.
#[test]
fn test_window_navigation_and_last_window() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();

    let link1 = sess
        .new_window(
            NewWindowOptions::default()
                .name("nav-win-1")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    let link2 = sess
        .new_window(
            NewWindowOptions::default()
                .name("nav-win-2")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();

    // Focus link1
    link1.select().unwrap();

    // Focus link2
    link2.select().unwrap();

    // Last window returns to link1
    sess.last_window().unwrap();

    // Next window and previous window
    sess.next_window().unwrap();
    sess.previous_window().unwrap();
}

/// Tests piping pane output and stopping the pipe.
#[test]
fn test_pane_pipe_output_lifecycle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("pipe-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let pane = win.active_pane().unwrap();

    // Start pipe to cat
    pane.pipe(
        "cat",
        PipeOptions {
            output: true,
            ..Default::default()
        },
    )
    .unwrap();

    // Stop pipe
    pane.stop_pipe().unwrap();
}

/// Tests pane capture with various flags: join_wrapped, include_escapes, and preserve_spaces.
#[test]
fn test_pane_capture_with_various_flags() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let win = sess
        .new_window(
            NewWindowOptions::default()
                .name("capture-flags-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap()
        .window();

    let pane = win.active_pane().unwrap();

    // Capture bytes with join_wrapped
    let data = pane
        .capture(CaptureOptions {
            join_wrapped: true,
            preserve_spaces: true,
            ..Default::default()
        })
        .unwrap();
    assert!(!data.is_empty());

    // Capture string with include_escapes
    let text = pane
        .capture_string(CaptureOptions {
            include_escapes: true,
            ..Default::default()
        })
        .unwrap();
    let _ = text;
}

/// Tests session creation with native session environment variables.
#[test]
fn test_new_session_with_session_env() {
    let server = TmuxTestServer::new().unwrap();

    let mut env_map = HashMap::new();
    env_map.insert(
        "MY_CUSTOM_SESSION_VAR".to_string(),
        "custom_val_42".to_string(),
    );

    let sess = server
        .new_session(
            NewSessionOptions::default()
                .name("custom-sess-env")
                .program(Program::exec("/bin/sh", &[] as &[&str]))
                .size(Size {
                    width: 80,
                    height: 24,
                }),
        )
        .unwrap();

    // Set and verify session-scoped environment variable
    sess.environment()
        .set("MY_CUSTOM_SESSION_VAR", "custom_val_42")
        .unwrap();
    let val = sess.environment().get("MY_CUSTOM_SESSION_VAR").unwrap();
    assert_eq!(val.as_deref(), Some("custom_val_42"));
}

/// Tests window respawn with kill flag.
#[test]
fn test_window_and_pane_respawn() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();
    let link = sess
        .new_window(
            NewWindowOptions::default()
                .name("respawn-test-win")
                .program(Program::exec("/bin/sh", &[] as &[&str])),
        )
        .unwrap();
    let win = link.window();
    let pane = win.active_pane().unwrap();

    // Respawn pane with kill: true
    pane.respawn(RespawnOptions {
        kill: true,
        program: Some(Program::exec("/bin/sh", &[] as &[&str])),
        ..Default::default()
    })
    .unwrap();

    // Respawn window with kill: true
    win.respawn(RespawnOptions {
        kill: true,
        program: Some(Program::exec("/bin/sh", &[] as &[&str])),
        ..Default::default()
    })
    .unwrap();
}
