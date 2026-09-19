//! Integration tests for UI dialogs, menus, popups, and prompts.

use rstmux::clients::{DisplayPanesOptions, PopupOptions, RefreshOptions};
use rstmux::control::ControlOptions;
use rstmux::create::Program;
use rstmux::testing::TmuxTestServer;
#[test]
fn test_client_display_panes_and_refresh() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    client
        .refresh(RefreshOptions {
            status: true,
            ..Default::default()
        })
        .unwrap();

    client
        .display_panes(DisplayPanesOptions {
            background: true,
            ..Default::default()
        })
        .unwrap();

    client.message("client status message").unwrap();
    conn.close().unwrap();
}

#[test]
fn test_client_popup_and_close() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(&sess, ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    client
        .popup(PopupOptions {
            width: Some("50%".to_string()),
            height: Some("50%".to_string()),
            title: Some("My Popup".to_string()),
            close_on_exit: true,
            program: Some(Program::shell("echo 'inside popup'")),
            ..Default::default()
        })
        .unwrap();

    client.close_popup().unwrap();
    conn.close().unwrap();
}

#[test]
fn test_pane_message() {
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

    pane.message("test status message").unwrap();
}
