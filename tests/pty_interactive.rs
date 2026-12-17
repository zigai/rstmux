//! Integration tests using portable-pty for real pseudo-terminal interactive testing.

use std::env;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use rstmux::clients::{Menu, MenuItem, MenuOptions};
use rstmux::config::StartPolicy;
use rstmux::input::Key;
use rstmux::testing::TmuxTestServer;

#[test]
fn test_interactive_pty_terminal_and_menu() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // 1. Open a real OS pseudo-terminal pair via portable-pty
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();

    // 2. Build the command that attaches to the session
    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());
    let mut cmd = CommandBuilder::new(binary);
    cmd.env("TERM", "xterm-256color");

    if let Ok(p) = env::var("PATH") {
        cmd.env("PATH", p);
    }

    let base_args = server.base_args(StartPolicy::ExistingOnly);
    for a in base_args {
        cmd.arg(a);
    }
    cmd.arg("attach-session");
    cmd.arg("-t");
    cmd.arg(sess.id().as_str());

    let mut child = pair.slave.spawn_command(cmd).unwrap();
    let mut master_writer = pair.master.take_writer().unwrap();
    let mut master_reader = pair.master.try_clone_reader().unwrap();
    // Background thread to read PTY output so buffer does not block
    let output = Arc::new(Mutex::new(Vec::new()));
    let out_clone = Arc::clone(&output);
    let _reader_handle = thread::spawn(move || {
        let mut buf = [0u8; 1024];
        while let Ok(n) = master_reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Some(chunk) = buf.get(..n) {
                out_clone.lock().extend_from_slice(chunk);
            }
        }
    });

    thread::sleep(Duration::from_millis(250));

    let clients = server.clients().unwrap();
    if clients.is_empty() {
        let guard = output.lock();
        let raw_out = String::from_utf8_lossy(&guard);
        panic!("expected attached client on PTY, pty output: {raw_out:?}");
    }
    let client = clients
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap();

    // 3. Display an interactive menu on this real terminal client
    let menu = Menu::new(
        "Interactive Menu",
        vec![
            MenuItem::entry(
                "Option 1",
                Some(Key::new("1").unwrap()),
                Some("set-option -g @menu_result opt1".to_string()),
            ),
            MenuItem::separator(),
            MenuItem::entry(
                "Option 2",
                Some(Key::new("2").unwrap()),
                Some("set-option -g @menu_result opt2".to_string()),
            ),
        ],
    );

    let client_clone = client.clone();
    let menu_thread = thread::spawn(move || {
        return client_clone.menu(
            &menu,
            MenuOptions::default(),
            Instant::now() + Duration::from_secs(5),
        );
    });

    thread::sleep(Duration::from_millis(200));

    // 4. Send key '2' via the PTY master to select Option 2
    master_writer.write_all(b"2").unwrap();
    master_writer.flush().unwrap();

    menu_thread.join().unwrap().unwrap();

    thread::sleep(Duration::from_millis(150));

    // 5. Verify the option was set on the server
    let res = server
        .global_session_options()
        .user("@menu_result")
        .unwrap();
    assert_eq!(res.effective.as_deref(), Some(OsStr::new("opt2")));

    // Cleanup: detach client and kill PTY process
    client.detach().unwrap();

    drop(master_writer);

    if let Err(error) = child.kill() {
        assert!(
            child.try_wait().unwrap().is_some(),
            "failed to stop PTY child: {error}"
        );
    }
    child.wait().unwrap();
}
