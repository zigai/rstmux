//! Integration tests for interactive terminal attachment, prepared commands, and PTY resize.

use std::env;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::process::{Pid, Signal, kill_process};

use rstmux::attach::AttachOptions;
use rstmux::command::Command;
use rstmux::config::StartPolicy;
use rstmux::error::Error;
use rstmux::testing::TmuxTestServer;

#[expect(
    clippy::unwrap_used,
    clippy::type_complexity,
    reason = "test fixture helper"
)]
fn attach_pty_client(
    server: &TmuxTestServer,
    session_id: &str,
    extra_args: &[&str],
    size: PtySize,
) -> (
    Box<dyn MasterPty + Send>,
    Box<dyn portable_pty::Child + Send + Sync>,
    Arc<Mutex<Vec<u8>>>,
) {
    let pty_system = native_pty_system();
    let pair = pty_system.openpty(size).unwrap();

    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());
    let mut cmd = CommandBuilder::new(binary);
    cmd.env("TERM", "xterm-256color");

    if let Ok(p) = env::var("PATH") {
        cmd.env("PATH", p);
    }
    for a in server.base_args(StartPolicy::ExistingOnly) {
        cmd.arg(a);
    }
    cmd.arg("attach-session");
    cmd.arg("-t");
    cmd.arg(session_id);

    for arg in extra_args {
        cmd.arg(*arg);
    }

    let child = pair.slave.spawn_command(cmd).unwrap();
    let mut reader = pair.master.try_clone_reader().unwrap();
    let output = Arc::new(Mutex::new(Vec::new()));
    let out_clone = Arc::clone(&output);

    thread::spawn(move || {
        let mut buf = [0u8; 1024];

        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Some(chunk) = buf.get(..n) {
                out_clone.lock().extend_from_slice(chunk);
            }
        }

        return;
    });

    return (pair.master, child, output);
}

fn stop_client(child: &mut (dyn portable_pty::Child + Send + Sync)) -> io::Result<()> {
    if let Err(error) = child.kill()
        && child.try_wait()?.is_none()
    {
        return Err(error);
    }
    child.wait()?;
    return Ok(());
}

#[test]
fn connection_bound_prepared_commands_cannot_escape_lifetime() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let connection = fixture
        .open_control(session.id(), Default::default())
        .unwrap();
    let server = connection.subprocess_server();
    let command = Command::with_args("rename-session", &["must-not-run"]).unwrap();

    assert!(matches!(
        server.prepare_attach(session.id(), AttachOptions::default()),
        Err(Error::TransportUnsupported(_))
    ));
    assert!(matches!(
        server.prepare_terminal(&command),
        Err(Error::TransportUnsupported(_))
    ));
    assert!(matches!(
        server.prepare_default_terminal(),
        Err(Error::TransportUnsupported(_))
    ));
    assert!(matches!(
        server.prepare_foreground_server(),
        Err(Error::TransportUnsupported(_))
    ));
    assert!(matches!(
        server.prepare_root_shell("exit 0"),
        Err(Error::TransportUnsupported(_))
    ));
    assert!(matches!(
        server.run_root_shell("exit 0"),
        Err(Error::TransportUnsupported(_))
    ));
    connection.close().unwrap();
    assert!(server.prepare_terminal(&command).is_err());
    assert!(fixture.require_session("fixture").is_ok());
}

/// Verifies default attach options prepare an attach-session command with session ID and base args.
#[test]
fn test_prepare_attach_default_args() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let mut prep = server
        .prepare_attach(sess.id(), AttachOptions::default())
        .unwrap();
    let args: Vec<String> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_string_lossy().to_string())
        .collect();

    let attach_pos = args
        .iter()
        .position(|a| return a == "attach-session")
        .unwrap();
    let attach_args = &args[attach_pos..];
    assert!(attach_args.contains(&"-t".to_string()));
    assert!(attach_args.contains(&sess.id().as_str().to_string()));
    assert!(!attach_args.contains(&"-r".to_string()));
    assert!(!attach_args.contains(&"-E".to_string()));
    assert!(!attach_args.contains(&"-d".to_string()));
    assert!(!attach_args.contains(&"-x".to_string()));
    assert!(!attach_args.contains(&"-c".to_string()));
    assert!(!attach_args.contains(&"-f".to_string()));

    return;
}

/// Verifies boolean CLI flags (-r, -E, -d, -x) are mapped into prepared attach arguments.
#[test]
fn test_prepare_attach_boolean_flags() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let opts = AttachOptions {
        read_only: true,
        preserve_env: true,
        detach_others: true,
        sighup_parent: true,
        dir: None,
        flags: Vec::new(),
    };

    let mut prep = server.prepare_attach(sess.id(), opts).unwrap();
    let args: Vec<String> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_string_lossy().to_string())
        .collect();

    assert!(args.contains(&"-r".to_string()));
    assert!(args.contains(&"-E".to_string()));
    assert!(args.contains(&"-d".to_string()));
    assert!(args.contains(&"-x".to_string()));

    return;
}

/// Verifies client working directory flag (-c) is set in prepared attach invocation.
#[test]
fn test_prepare_attach_working_dir() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let dir = tempfile::tempdir().unwrap();

    let opts = AttachOptions {
        dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    };

    let mut prep = server.prepare_attach(sess.id(), opts).unwrap();
    let args: Vec<String> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_string_lossy().to_string())
        .collect();

    assert!(args.contains(&"-c".to_string()));
    assert!(args.contains(&dir.path().to_string_lossy().to_string()));

    return;
}

/// Verifies `prepare_attach` rejects directory paths containing NUL characters.
#[test]
fn test_prepare_attach_working_dir_nul_rejected() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let opts = AttachOptions {
        dir: Some(PathBuf::from("/tmp/invalid\0path")),
        ..Default::default()
    };

    let res = server.prepare_attach(sess.id(), opts);
    assert!(matches!(res, Err(Error::InvalidArgument(_))));

    return;
}

/// Verifies client flags (-f) are comma-joined and passed in prepared attach invocation.
#[test]
fn test_prepare_attach_client_flags() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let opts = AttachOptions {
        flags: vec!["waitexit".to_string(), "read-only".to_string()],
        ..Default::default()
    };

    let mut prep = server.prepare_attach(sess.id(), opts).unwrap();
    let args: Vec<String> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_string_lossy().to_string())
        .collect();

    assert!(args.contains(&"-f".to_string()));
    assert!(args.contains(&"waitexit,read-only".to_string()));

    return;
}

/// Verifies `prepare_terminal` constructs an interactive command invocation with specific wire args.
#[test]
fn test_prepare_terminal_command() {
    let server = TmuxTestServer::new().unwrap();
    let cmd = Command::with_args("new-window", &["-n", "prepared_win"]).unwrap();

    let mut prep = server.prepare_terminal(&cmd).unwrap();
    let args: Vec<String> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_string_lossy().to_string())
        .collect();

    assert!(args.contains(&"new-window".to_string()));
    assert!(args.contains(&"-n".to_string()));
    assert!(args.contains(&"prepared_win".to_string()));

    return;
}

/// Verifies `prepare_default_terminal` produces a command matching the base server arguments.
#[test]
fn test_prepare_default_terminal() {
    let server = TmuxTestServer::new().unwrap();
    let mut prep = server.prepare_default_terminal().unwrap();

    let args: Vec<_> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_os_string())
        .collect();

    let expected = server.base_args(StartPolicy::AllowStart);
    assert_eq!(args, expected);

    return;
}

/// Verifies `prepare_foreground_server` includes -D as the first daemon flag.
#[test]
fn test_prepare_foreground_server() {
    let server = TmuxTestServer::new().unwrap();
    let mut prep = server.prepare_foreground_server().unwrap();

    let args: Vec<String> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_string_lossy().to_string())
        .collect();

    assert_eq!(args.first().map(String::as_str), Some("-D"));

    return;
}

/// Verifies `prepare_root_shell` constructs shell invocation (-c) and rejects NUL bytes.
#[test]
fn test_prepare_root_shell_and_error() {
    let server = TmuxTestServer::new().unwrap();

    let mut prep = server.prepare_root_shell("echo hello_root").unwrap();
    let args: Vec<String> = prep
        .command_mut()
        .get_args()
        .map(|s| return s.to_string_lossy().to_string())
        .collect();

    assert!(args.contains(&"-c".to_string()));
    assert!(args.contains(&"echo hello_root".to_string()));

    let res = server.prepare_root_shell("echo bad\0shell");
    assert!(matches!(res, Err(Error::InvalidArgument(_))));

    return;
}

/// Verifies `run_root_shell` executes command and captures stdout output.
#[test]
fn test_run_root_shell_execution() {
    let server = TmuxTestServer::new().unwrap();
    let res = server.run_root_shell("printf 'root_test_success'").unwrap();

    assert_eq!(res.exit_code, Some(0));
    assert_eq!(res.stdout_string().unwrap(), "root_test_success");

    return;
}

/// Verifies real interactive PTY client attachment lifecycle and detachment.
#[test]
fn test_interactive_pty_attach_and_detach() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let (master, mut child, _out) = attach_pty_client(
        &server,
        sess.id().as_str(),
        &[],
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );

    // Wait for client to connect to server
    let mut attached_client = None;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if let Some(c) = clients.first() {
            attached_client = Some(c.handle(server.server().clone()).unwrap());
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert!(attached_client.is_some(), "PTY client failed to attach");
    let client = attached_client.unwrap();

    // Detach client cleanly
    client.detach().unwrap();

    // Verify client is detached
    let mut detached = false;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if clients.is_empty() {
            detached = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(detached, "client should have detached");

    drop(master);

    stop_client(child.as_mut()).unwrap();
    return;
}

/// Verifies interactive PTY client attached with read-only flag (-r) reports `read_only`: true.
#[test]
fn test_interactive_pty_attach_read_only() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let (master, mut child, _out) = attach_pty_client(
        &server,
        sess.id().as_str(),
        &["-r"],
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );

    let mut read_only = None;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if let Some(c) = clients.first() {
            read_only = Some(c.read_only);
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert_eq!(read_only, Some(true), "expected client to be read-only");

    drop(master);

    stop_client(child.as_mut()).unwrap();
    return;
}

/// Verifies interactive PTY client attached with working directory (-c) updates session path.
#[test]
fn test_interactive_pty_attach_working_dir() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dir_str = dir.path().to_string_lossy().to_string();

    let (master, mut child, _out) = attach_pty_client(
        &server,
        sess.id().as_str(),
        &["-c", &dir_str],
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );

    let mut attached = false;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if !clients.is_empty() {
            attached = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(attached, "client failed to attach");

    // Check session path via format
    let cmd = Command::with_args("display-message", &["-p", "-F", "#{session_path}"]).unwrap();
    let res = server.run(&cmd).unwrap();
    assert_eq!(res.stdout_string().unwrap().trim(), dir_str);

    drop(master);

    stop_client(child.as_mut()).unwrap();
    return;
}

/// Verifies attaching client 2 with -d detaches existing client 1 on the same session.
#[test]
fn test_interactive_pty_detach_others() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // 1. Attach client 1
    let (master1, mut child1, _out1) = attach_pty_client(
        &server,
        sess.id().as_str(),
        &[],
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );

    let mut client1_pid = None;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if let Some(c) = clients.first() {
            client1_pid = c.pid;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(client1_pid.is_some(), "client 1 failed to attach");

    // 2. Attach client 2 with detach-others (-d)
    let (master2, mut child2, _out2) = attach_pty_client(
        &server,
        sess.id().as_str(),
        &["-d"],
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );

    // Verify client 1 is detached and client 2 is active
    let mut client1_detached = false;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if !clients.iter().any(|c| return c.pid == client1_pid) && clients.len() == 1 {
            client1_detached = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        client1_detached,
        "client 1 was not detached after client 2 attached with -d"
    );

    drop(master1);

    stop_client(child1.as_mut()).unwrap();

    drop(master2);

    stop_client(child2.as_mut()).unwrap();
    return;
}

/// Verifies resizing PTY master dynamically updates client geometry in tmux.
#[test]
fn test_interactive_pty_resize_updates_geometry() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let (master, mut child, _out) = attach_pty_client(
        &server,
        sess.id().as_str(),
        &[],
        PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        },
    );

    let mut client_pid = None;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if let Some(c) = clients.first() {
            assert_eq!(c.width, 80);
            assert_eq!(c.height, 24);
            client_pid = c.pid;
            break;
        }

        thread::sleep(Duration::from_millis(50));
    }
    assert!(client_pid.is_some(), "client failed to attach");

    // Dynamically resize PTY
    master
        .resize(PtySize {
            rows: 50,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();

    // Signal client process with SIGWINCH
    if let Some(pid) = client_pid {
        let raw_pid = i32::try_from(pid).unwrap_or(0);
        if let Some(proc_pid) = Pid::from_raw(raw_pid) {
            kill_process(proc_pid, Signal::WINCH).unwrap();
        }
    }

    // Await updated client geometry
    let mut resized = false;
    let deadline = Instant::now() + Duration::from_secs(3);

    while Instant::now() < deadline {
        let clients = server.clients().unwrap();

        if let Some(c) = clients.first()
            && c.width == 120
            && c.height == 50
        {
            resized = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert!(
        resized,
        "timed out waiting for client geometry to update to 120x50"
    );

    drop(master);

    stop_client(child.as_mut()).unwrap();
    return;
}

/// Verifies dropping master PTY triggers hangup and detaches client cleanly.
#[test]
fn test_interactive_pty_master_hangup_teardown() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();

    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());
    let mut cmd = CommandBuilder::new(binary);
    cmd.env("TERM", "xterm-256color");

    if let Ok(p) = env::var("PATH") {
        cmd.env("PATH", p);
    }
    for a in server.base_args(StartPolicy::ExistingOnly) {
        cmd.arg(a);
    }
    cmd.arg("attach-session");
    cmd.arg("-t");
    cmd.arg(sess.id().as_str());

    let mut child = pair.slave.spawn_command(cmd).unwrap();
    let master = pair.master;
    drop(pair.slave);

    let mut attached = false;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if !clients.is_empty() {
            attached = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(attached, "client failed to attach");

    // Close master PTY simulating terminal hangup
    drop(master);

    // Wait for client to exit and disappear from tmux
    let mut cleaned_up = false;

    for _ in 0..50 {
        let clients = server.clients().unwrap();
        if clients.is_empty() {
            cleaned_up = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert!(cleaned_up, "client failed to clean up after master hangup");

    stop_client(child.as_mut()).unwrap();
    return;
}
