//! Lifecycle guarantees of isolated tmux fixtures.

#![cfg(target_os = "linux")]

use std::env;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write, stderr};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command as ProcessCommand, Stdio};
use std::str;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use rstmux::Error;
use rstmux::command::Command;
use rstmux::create::{NewSessionOptions, Program, RespawnOptions};
use rstmux::testing::TmuxTestServer;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{Mode, OFlags, openat};
use rustix::io::Errno;
use rustix::process::{
    DumpableBehavior, Pid, PidfdFlags, Signal, geteuid, pidfd_open, pidfd_send_signal,
    set_dumpable_behavior,
};

// An intentionally unreadable child must not overlap another fixture's sweep.
static FIXTURE_LOCK: Mutex<()> = Mutex::new(());

#[expect(
    clippy::unwrap_used,
    reason = "The fixture socket is constructed inside a private directory; a missing parent invalidates test setup"
)]
fn directory(fixture: &TmuxTestServer) -> PathBuf {
    return fixture
        .endpoint()
        .socket_path()
        .parent()
        .unwrap()
        .to_path_buf();
}

#[expect(
    clippy::unwrap_used,
    reason = "Failure to open or read process evidence must abort this test fixture's ownership proof"
)]
fn read_proc(directory: &File, name: &str) -> Vec<u8> {
    let fd = openat(
        directory,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    let mut bytes = Vec::new();
    File::from(fd).read_to_end(&mut bytes).unwrap();
    return bytes;
}

#[expect(
    clippy::unwrap_used,
    reason = "The private daemon must expose its exact UTF-8 fixture token for ownership tests"
)]
fn fixture_token(fixture: &TmuxTestServer) -> String {
    let pid = fixture.probe().unwrap().identity.pid;
    let environment = fs::read(format!("/proc/{pid}/environ")).unwrap();
    return String::from_utf8(
        environment
            .split(|byte| return *byte == 0)
            .find_map(|entry| return entry.strip_prefix(b"TMUX_FIXTURE_ID="))
            .unwrap()
            .to_vec(),
    )
    .unwrap();
}

struct ProcessWitness {
    pid: u32,
    fd: OwnedFd,
}

impl ProcessWitness {
    #[expect(
        clippy::unwrap_used,
        reason = "Each process proof requires readable, valid proc evidence and a live pidfd; missing evidence must fail test setup"
    )]
    fn owned(pid: u32, token: &str) -> Self {
        assert!(pid > 1 && pid != process::id());
        let directory = File::open(format!("/proc/{pid}")).unwrap();
        let stat = read_proc(&directory, "stat");
        let status = read_proc(&directory, "status");
        let environment = read_proc(&directory, "environ");
        let uid = status
            .split(|byte| return *byte == b'\n')
            .find_map(|line| return line.strip_prefix(b"Uid:"))
            .unwrap()
            .split(u8::is_ascii_whitespace)
            .filter(|word| return !word.is_empty())
            .nth(1)
            .unwrap();
        assert_eq!(
            str::from_utf8(uid).unwrap().parse::<u32>().unwrap(),
            geteuid().as_raw()
        );
        let entry = format!("TMUX_FIXTURE_ID={token}");
        assert_eq!(
            environment
                .split(|byte| return *byte == 0)
                .filter(|value| return value.starts_with(b"TMUX_FIXTURE_ID="))
                .collect::<Vec<_>>(),
            vec![entry.as_bytes()]
        );
        let fd = pidfd_open(
            Pid::from_raw(i32::try_from(pid).unwrap()).unwrap(),
            PidfdFlags::empty(),
        )
        .unwrap();
        // The same open proc directory must retain the same kernel incarnation
        // and ownership evidence around pidfd acquisition.
        let ticks = |stat: &[u8]| {
            return stat
                .rsplit(|byte| return *byte == b')')
                .next()
                .unwrap()
                .split(u8::is_ascii_whitespace)
                .filter(|word| return !word.is_empty())
                .nth(19)
                .unwrap()
                .to_vec();
        };
        assert_eq!(ticks(&read_proc(&directory, "stat")), ticks(&stat));
        assert_eq!(
            read_proc(&directory, "status")
                .split(|byte| return *byte == b'\n')
                .find(|line| return line.starts_with(b"Uid:")),
            status
                .split(|byte| return *byte == b'\n')
                .find(|line| return line.starts_with(b"Uid:"))
        );
        assert_eq!(read_proc(&directory, "environ"), environment);
        let witness = Self { pid, fd };
        assert!(!witness.exited());

        return witness;
    }

    #[expect(
        clippy::unwrap_used,
        reason = "A failed pidfd poll invalidates the process-exit assertion"
    )]
    fn exited(&self) -> bool {
        let mut descriptors = [PollFd::new(&self.fd, PollFlags::IN)];
        return poll(
            &mut descriptors,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        )
        .unwrap()
            != 0;
    }

    fn wait_exit(&self) {
        wait_readable(&self.fd);
        assert!(self.exited(), "private process {} did not exit", self.pid);
    }
}

impl Drop for ProcessWitness {
    fn drop(&mut self) {
        // This fd refers only to the independently proven private incarnation.
        // Drop is the terminal best-effort cleanup boundary for this proven pidfd.
        if let Err(error) = pidfd_send_signal(&self.fd, Signal::KILL)
            && error != Errno::SRCH
        {
            drop(writeln!(
                stderr(),
                "fixture process {} cleanup failed: {error}",
                self.pid
            ));
        }
    }
}

#[expect(
    clippy::unwrap_used,
    reason = "A failed poll invalidates the bounded process barrier"
)]
fn wait_readable(fd: &impl AsFd) {
    let mut descriptors = [PollFd::new(fd, PollFlags::IN)];
    assert_eq!(
        poll(
            &mut descriptors,
            Some(&Timespec {
                tv_sec: 3,
                tv_nsec: 0
            })
        )
        .unwrap(),
        1,
        "private process barrier timed out"
    );
    assert!(
        descriptors[0]
            .revents()
            .intersects(PollFlags::IN | PollFlags::HUP)
    );
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            // Drop is the terminal best-effort cleanup boundary for this child.
            drop(self.0.kill());
        }
        // Reap the child even if it already exited; Drop cannot return an error.
        drop(self.0.wait());
    }
}

#[expect(
    clippy::unwrap_used,
    reason = "The private child must connect and send its PID before the bounded barrier expires"
)]
fn accept_child(listener: &UnixListener) -> (UnixStream, u32) {
    wait_readable(listener);
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut pid = [0; 4];
    stream.read_exact(&mut pid).unwrap();
    return (stream, u32::from_le_bytes(pid));
}

#[expect(
    clippy::unwrap_used,
    reason = "The running test executable must be available to spawn the private fixture child"
)]
fn child_command(fixture: &TmuxTestServer, mode: &str, barrier: &Path) -> ProcessCommand {
    let mut command = ProcessCommand::new(env::current_exe().unwrap());
    command
        .args(["--exact", "fixture_cleanup_child", "--nocapture"])
        .env("RSTMUX_FIXTURE_CHILD_MODE", mode)
        .env("RSTMUX_FIXTURE_BARRIER", barrier)
        .env("TMUX_FIXTURE_ID", fixture_token(fixture))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    return command;
}

#[test]
fn fixture_cleanup_child() {
    let Some(mode) = env::var_os("RSTMUX_FIXTURE_CHILD_MODE") else {
        return;
    };
    if mode == "opaque" {
        set_dumpable_behavior(DumpableBehavior::NotDumpable).unwrap();
    }

    let barrier = PathBuf::from(env::var_os("RSTMUX_FIXTURE_BARRIER").unwrap());
    let mut stream = UnixStream::connect(&barrier).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    stream.write_all(&process::id().to_le_bytes()).unwrap();
    let mut release = [0];
    stream.read_exact(&mut release).unwrap();

    if mode == "opaque" {
        set_dumpable_behavior(DumpableBehavior::Dumpable).unwrap();
    } else {
        fs::write(
            barrier.parent().unwrap().join("late-write"),
            b"writer still owns directory",
        )
        .unwrap();
    }

    stream.write_all(b"ack").unwrap();
    // Keep the process and any inherited output pipe alive until fixture cleanup.
    drop(stream.read(&mut release));
}

#[test]
fn explicit_close_removes_private_directory_and_is_idempotent() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let mut fixture = TmuxTestServer::new().unwrap();
    let directory = fixture
        .endpoint()
        .socket_path()
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(directory.is_dir());

    fixture.close().unwrap();
    assert!(!directory.exists());
    fixture.close().unwrap();
}

#[test]
fn drop_removes_private_directory() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let fixture = TmuxTestServer::new().unwrap();
    let directory = fixture
        .endpoint()
        .socket_path()
        .parent()
        .unwrap()
        .to_path_buf();
    drop(fixture);
    assert!(!directory.exists());
}

#[test]
fn close_stops_replacement_daemon_on_the_same_socket() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let mut fixture = TmuxTestServer::new().unwrap();
    let directory = fixture
        .endpoint()
        .socket_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let original = fixture.probe().unwrap().identity;
    let shutdown = fixture.run(&Command::new("kill-server").unwrap()).unwrap();
    assert_eq!(shutdown.exit_code, Some(0));
    fixture
        .new_session(
            NewSessionOptions::default()
                .name("replacement")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();
    assert_ne!(fixture.probe().unwrap().identity, original);

    fixture.close().unwrap();
    assert!(!directory.exists());
}

#[test]
fn close_stops_sessionless_daemon_without_signaling_unrelated_process() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let mut fixture = TmuxTestServer::new().unwrap();
    let directory = fixture
        .endpoint()
        .socket_path()
        .parent()
        .unwrap()
        .to_path_buf();
    let mut unrelated = ProcessCommand::new("/bin/sh")
        .args(["-c", "exec sleep 30", "unrelated"])
        .arg(&directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let set = fixture
        .run(&Command::with_args("set-option", &["-s", "exit-empty", "off"]).unwrap())
        .unwrap();
    assert_eq!(set.exit_code, Some(0));
    let kill = fixture
        .run(&Command::with_args("kill-session", &["-t", "fixture"]).unwrap())
        .unwrap();
    assert_eq!(kill.exit_code, Some(0));

    let result = fixture.close();
    let still_running = unrelated.try_wait().unwrap().is_none();

    if still_running {
        unrelated.kill().unwrap();
        unrelated.wait().unwrap();
    }

    result.unwrap();
    assert!(still_running, "unrelated process was signaled");
    assert!(!directory.exists());
}

#[test]
fn failed_startup_cleans_up_daemon_before_returning() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    if env::var_os("RSTMUX_TEST_FAILED_START").is_some() {
        assert!(TmuxTestServer::new().is_err());
        return;
    }
    let cache = PathBuf::from(env::var_os("HOME").unwrap()).join(".cache");
    let dir = tempfile::Builder::new()
        .prefix("rstmux-failed-start-")
        .tempdir_in(cache)
        .unwrap();
    let script = dir.path().join("tmux");
    let socket_file = dir.path().join("socket");
    let real = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());
    let shell_quote = |value: &[u8]| {
        let mut quoted = vec![b'\''];
        for &byte in value {
            if byte == b'\'' {
                quoted.extend_from_slice(b"'\\''");
            } else {
                quoted.push(byte);
            }
        }
        quoted.push(b'\'');
        return quoted;
    };
    let mut source = b"#!/bin/sh\nREAL=".to_vec();
    source.extend(shell_quote(real.as_os_str().as_bytes()));
    source.extend_from_slice(b"\nSOCKET_FILE=");
    source.extend(shell_quote(socket_file.as_os_str().as_bytes()));
    source.extend_from_slice(
        b"\nprevious=\nfor arg do\n\
         if [ \"$previous\" = -S ]; then printf '%s' \"$arg\" > \"$SOCKET_FILE\"; fi\n\
         previous=$arg\ndone\ncase \"$*\" in\n\
         *new-session*) \"$REAL\" \"$@\"; exit 1 ;;\n\
         *) exec \"$REAL\" \"$@\" ;;\nesac\n",
    );
    fs::write(&script, source).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let status = ProcessCommand::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "failed_startup_cleans_up_daemon_before_returning",
        ])
        .env("RSTMUX_TEST_FAILED_START", "1")
        .env("TMUX_TEST_BINARY", &script)
        .status()
        .unwrap();
    assert!(status.success());
    let socket = fs::read_to_string(socket_file).unwrap();
    assert!(!Path::new(&socket).parent().unwrap().exists());
}

#[test]
fn stopped_daemon_is_reaped_before_close_or_drop_removes_directory() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    for explicit in [true, false] {
        let mut fixture = TmuxTestServer::new().unwrap();
        let directory = directory(&fixture);
        let pid = fixture.probe().unwrap().identity.pid;
        let daemon = ProcessWitness::owned(pid, &fixture_token(&fixture));
        pidfd_send_signal(&daemon.fd, Signal::STOP).unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            if status
                .lines()
                .any(|line| return line.starts_with("State:\tT"))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "daemon did not enter stopped state"
            );
            thread::yield_now();
        }

        if explicit {
            fixture.close().unwrap();
        } else {
            drop(fixture);
        }

        assert!(
            daemon.exited(),
            "cleanup returned with stopped daemon alive"
        );
        assert!(!directory.exists());
    }
}

#[test]
fn close_keeps_directory_until_delayed_writer_exits() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let mut fixture = TmuxTestServer::new().unwrap();
    let directory = directory(&fixture);
    let daemon = ProcessWitness::owned(
        fixture.probe().unwrap().identity.pid,
        &fixture_token(&fixture),
    );
    let barrier = directory.join("barrier");
    let listener = UnixListener::bind(&barrier).unwrap();
    let _child = ChildGuard(child_command(&fixture, "writer", &barrier).spawn().unwrap());
    let (mut stream, pid) = accept_child(&listener);
    let writer = ProcessWitness::owned(pid, &fixture_token(&fixture));

    let cleanup = thread::spawn(move || return fixture.close());
    daemon.wait_exit();
    assert!(
        !writer.exited(),
        "test writer did not survive graceful daemon exit"
    );
    assert!(
        directory.is_dir(),
        "directory removed while writer could still write"
    );
    stream.write_all(b"go").unwrap();
    let mut ack = [0; 3];
    stream.read_exact(&mut ack).unwrap();
    assert_eq!(&ack, b"ack");
    assert_eq!(
        fs::read(directory.join("late-write")).unwrap(),
        b"writer still owns directory"
    );
    cleanup.join().unwrap().unwrap();

    assert!(writer.exited(), "close returned with delayed writer alive");
    assert!(!directory.exists());
}

#[test]
fn drop_stops_child_holding_inherited_output_pipe() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let fixture = TmuxTestServer::new().unwrap();
    let directory = directory(&fixture);
    let barrier = directory.join("barrier");
    let listener = UnixListener::bind(&barrier).unwrap();
    let mut parent = ChildGuard(
        ProcessCommand::new("/bin/sh")
            .args(["-c", "exec \"$@\"", "private-pipe-parent"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", "fixture_cleanup_child", "--nocapture"])
            .env("RSTMUX_FIXTURE_CHILD_MODE", "writer")
            .env("RSTMUX_FIXTURE_BARRIER", &barrier)
            .env("TMUX_FIXTURE_ID", fixture_token(&fixture))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let output = parent.0.stdout.take().unwrap();
    let (_stream, pid) = accept_child(&listener);
    assert_eq!(pid, parent.0.id());
    let writer = ProcessWitness::owned(pid, &fixture_token(&fixture));
    assert!(
        fs::read_link(format!("/proc/{pid}/fd/1"))
            .unwrap()
            .as_os_str()
            .as_encoded_bytes()
            .starts_with(b"pipe:[")
    );
    assert!(!writer.exited());

    drop(fixture);

    assert!(writer.exited(), "Drop left a child holding the output pipe");
    parent.0.wait().unwrap();

    wait_readable(&output);

    let mut bytes = Vec::new();
    output.take(4096).read_to_end(&mut bytes).unwrap();
    assert!(!directory.exists());
}

#[test]
fn close_removes_directory_with_a_confirmed_dead_pane() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let mut fixture = TmuxTestServer::new().unwrap();
    let directory = directory(&fixture);
    let pane = fixture
        .panes()
        .unwrap()
        .remove(0)
        .handle(fixture.server().clone())
        .unwrap();
    let result = fixture
        .run(&Command::with_args("set-option", &["-w", "remain-on-exit", "on"]).unwrap())
        .unwrap();
    assert_eq!(result.exit_code, Some(0));
    pane.respawn(
        RespawnOptions::default()
            .kill(true)
            .program(Program::shell("exit 23")),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let info = pane.info().unwrap();
        if info.dead {
            assert_eq!(info.dead_status, Some(23));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "pane did not report process exit"
        );
        thread::yield_now();
    }

    fixture.close().unwrap();

    assert!(!directory.exists());
}

#[test]
fn incomplete_ownership_retains_directory_on_close_and_drop() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    for explicit in [true, false] {
        let fixture = TmuxTestServer::new().unwrap();
        let directory = directory(&fixture);
        let daemon = ProcessWitness::owned(
            fixture.probe().unwrap().identity.pid,
            &fixture_token(&fixture),
        );
        let barrier = directory.join("barrier");
        let listener = UnixListener::bind(&barrier).unwrap();
        let mut child = ChildGuard(child_command(&fixture, "opaque", &barrier).spawn().unwrap());
        let mut fixture = Some(fixture);
        let (mut stream, pid) = accept_child(&listener);
        assert_eq!(pid, child.0.id());
        // Prove the fault actually prevents ownership acquisition rather than
        // treating an ordinary live, fully observable writer as incomplete.
        assert_eq!(
            fs::read(format!("/proc/{pid}/environ")).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );

        if explicit {
            assert!(matches!(
                fixture.as_mut().unwrap().close().unwrap_err().root_cause(),
                Error::ShutdownIncomplete
            ));
        } else {
            drop(fixture.take());
        }

        assert!(
            child.0.try_wait().unwrap().is_none(),
            "unproven child was signaled"
        );
        assert!(daemon.exited());
        assert!(
            directory.is_dir(),
            "incomplete cleanup discarded its directory"
        );
        stream.write_all(b"go").unwrap();
        let mut ack = [0; 3];
        stream.read_exact(&mut ack).unwrap();
        assert_eq!(&ack, b"ack");
        drop(stream);
        assert!(child.0.wait().unwrap().success());

        if explicit {
            fixture.as_mut().unwrap().close().unwrap();
            assert!(!directory.exists());
        } else {
            fs::remove_dir_all(&directory).unwrap();
        }
    }
}

#[test]
fn close_kills_detached_pane_grandchild() {
    let _serial = FIXTURE_LOCK.lock().unwrap();
    let mut fixture = TmuxTestServer::new().unwrap();
    let dir = directory(&fixture);
    let token = fixture_token(&fixture);
    let pid_file = dir.join("grandchild.pid");
    let script = format!(
        "setsid /bin/sh -c 'echo $$ > \"{}\"; exec sleep 60' >/dev/null 2>&1 </dev/null & exec sleep 60",
        pid_file.display()
    );

    fixture
        .new_session(
            NewSessionOptions::default()
                .name("detached")
                .program(Program::shell(script)),
        )
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let grandchild_pid = loop {
        if let Ok(text) = fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse::<u32>()
            && pid > 1
        {
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "detached grandchild did not record its PID"
        );
        thread::sleep(Duration::from_millis(20));
    };

    let grandchild = ProcessWitness::owned(grandchild_pid, &token);

    fixture.close().unwrap();

    assert!(
        grandchild.exited(),
        "detached grandchild outlived fixture cleanup"
    );
    assert!(!dir.exists());
}
