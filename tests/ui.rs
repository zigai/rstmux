//! Integration tests for UI dialogs, menus, popups, and prompts.

use std::env;
use std::fs;
use std::io::Read;
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use rstmux::clients::{DisplayPanesOptions, PopupOptions, PromptOptions, RefreshOptions};
use rstmux::config::StartPolicy;
use rstmux::control::ControlOptions;
use rstmux::create::Program;
use rstmux::handles::Client;
use rstmux::testing::TmuxTestServer;

struct PtyClient {
    client: Client,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    reader: thread::JoinHandle<()>,
}

impl PtyClient {
    #[expect(
        clippy::unwrap_used,
        reason = "PTY fixture failures abort the integration test"
    )]
    fn attach(server: &TmuxTestServer, session_id: &str) -> Self {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let binary = env::var("TMUX_TEST_BINARY").unwrap_or_else(|_| return "tmux".to_string());
        let mut cmd = CommandBuilder::new(binary);
        cmd.env("TERM", "xterm-256color");

        if let Ok(path) = env::var("PATH") {
            cmd.env("PATH", path);
        }
        for arg in server.base_args(StartPolicy::ExistingOnly) {
            cmd.arg(arg);
        }
        cmd.arg("attach-session");
        cmd.arg("-t");
        cmd.arg(session_id);
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);

        let mut output = pair.master.try_clone_reader().unwrap();
        let reader = thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(size) = output.read(&mut buffer) {
                if size == 0 {
                    break;
                }
            }
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        let client = loop {
            if let Some(info) = server
                .clients()
                .unwrap()
                .into_iter()
                .find(|info| return !info.control)
            {
                break info.handle(server.server().clone()).unwrap();
            }
            assert!(
                Instant::now() < deadline,
                "interactive client did not attach"
            );
            thread::sleep(Duration::from_millis(10));
        };

        return Self {
            client,
            master: pair.master,
            child,
            reader,
        };
    }

    #[expect(
        clippy::unwrap_used,
        reason = "PTY fixture teardown failures abort the integration test"
    )]
    fn close(mut self) {
        self.client.detach().unwrap();
        if let Err(error) = self.child.kill() {
            assert!(
                self.child.try_wait().unwrap().is_some(),
                "failed to stop PTY client: {error}"
            );
        }
        self.child.wait().unwrap();
        drop(self.master);
        self.reader.join().unwrap();
    }
}

#[test]
fn test_client_display_panes_and_refresh() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    client
        .refresh(RefreshOptions {
            status: true,
            ..Default::default()
        })
        .unwrap();

    client
        .display_panes(DisplayPanesOptions::default())
        .unwrap();

    client.message("client status message").unwrap();

    conn.close().unwrap();
}

#[test]
fn test_client_popup_and_close() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let pty = PtyClient::attach(&server, sess.id().as_str());
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("popup-output");

    pty.client
        .popup(
            PopupOptions {
                width: Some("50%".to_string()),
                height: Some("50%".to_string()),
                title: Some("My Popup".to_string()),
                close_on_exit: true,
                program: Some(Program::shell(format!(
                    "printf popup > '{}'",
                    marker.display()
                ))),
                ..Default::default()
            },
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(fs::read_to_string(&marker).unwrap(), "popup");

    pty.client.close_popup().unwrap();
    pty.close();
}

#[test]
fn closing_a_running_popup_is_a_dismissal() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pty = PtyClient::attach(&server, session.id().as_str());
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("popup-ready");
    let program = Program::shell(format!("touch '{}'; exec sleep 60", marker.display()));
    let popup_client = pty.client.clone();
    let running = thread::spawn(move || {
        return popup_client.popup(
            PopupOptions {
                program: Some(program),
                close_on_exit: true,
                ..Default::default()
            },
            Instant::now() + Duration::from_secs(5),
        );
    });
    let deadline = Instant::now() + Duration::from_secs(3);

    while !marker.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(marker.exists(), "popup did not start");
    assert!(!running.is_finished(), "popup returned before dismissal");
    pty.client.close_popup().unwrap();

    running.join().unwrap().unwrap();

    pty.close();
}

#[test]
fn client_popup_uses_start_directory_and_prompt_targets_the_client() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pty = PtyClient::attach(&server, session.id().as_str());

    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("cwd");
    pty.client
        .popup(
            PopupOptions {
                dir: Some(dir.path().to_path_buf()),
                close_on_exit: true,
                program: Some(Program::shell(format!("pwd -P > '{}'", marker.display()))),
                ..Default::default()
            },
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
    let cwd = fs::read_to_string(&marker).unwrap();
    assert_eq!(
        cwd.trim_end(),
        dir.path().canonicalize().unwrap().to_str().unwrap()
    );

    pty.client
        .prompt(
            "Name #{session_name}:",
            PromptOptions {
                template: Some("display-message -p %%".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    pty.close();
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
