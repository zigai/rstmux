//! Integration tests covering residual commands and gap audit scenarios.
//!
//! Inherited from `gotmux/test/gaps_test.go`: clock-mode, send-prefix, clear-history,
//! rotate-window, and lock commands.

use rstmux::command::Command;
use rstmux::input::Key;
use rstmux::testing::TmuxTestServer;

#[test]
fn test_clock_mode_and_send_prefix() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = win.active_pane().unwrap();

    // 1. clock-mode in target pane
    let clock_cmd = Command::with_args("clock-mode", &["-t", pane.id().as_str()]).unwrap();
    server.run(&clock_cmd).unwrap();

    // Dismiss clock with 'q'
    pane.send_keys(&[Key::new("q").unwrap()]).unwrap();

    // 2. send-prefix
    let prefix_cmd = Command::with_args("send-prefix", &["-t", pane.id().as_str()]).unwrap();
    server.run(&prefix_cmd).unwrap();

    // 3. send-prefix -2 (secondary prefix)
    let prefix2_cmd = Command::with_args("send-prefix", &["-2", "-t", pane.id().as_str()]).unwrap();
    server.run(&prefix2_cmd).unwrap();
}

#[test]
fn test_clear_history_and_prompt_history() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = win.active_pane().unwrap();

    // Fill some history
    pane.submit("echo 1; echo 2; echo 3").unwrap();

    // Clear history
    let clear_cmd = Command::with_args("clear-history", &["-t", pane.id().as_str()]).unwrap();
    server.run(&clear_cmd).unwrap();

    // Clear history with hyperlinks flag -H
    let clear_h_cmd =
        Command::with_args("clear-history", &["-H", "-t", pane.id().as_str()]).unwrap();
    server.run(&clear_h_cmd).unwrap();

    // Clear prompt history
    let clear_prompt_cmd = Command::new("clear-prompt-history").unwrap();
    server.run(&clear_prompt_cmd).unwrap();
}

#[test]
fn test_rotate_window() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = win.active_pane().unwrap();

    // Split to have 2 panes for rotation
    let _p2 = pane.split(Default::default()).unwrap();

    // Rotate window downwards
    let rotate_d = Command::with_args("rotate-window", &["-D", "-t", win.id().as_str()]).unwrap();
    server.run(&rotate_d).unwrap();

    // Rotate window upwards
    let rotate_u = Command::with_args("rotate-window", &["-U", "-t", win.id().as_str()]).unwrap();
    server.run(&rotate_u).unwrap();
}
