//! Background dispatcher for interactive tmux control mode connections.
//!
//! Commands are pipelined: each request writes its command line followed by a
//! `display-message` nonce, and owns every client-issued (`flags=1`) output block until
//! the nonce block arrives. A single command can produce several blocks (for example
//! `if-shell` emits one per nested command), so counting blocks cannot match responses.

use std::collections::{HashMap, VecDeque};
use std::io::{Error as IoError, ErrorKind, Write};
use std::mem::take;
use std::os::fd::{AsFd, OwnedFd};
use std::process::{self, Child, ChildStderr, ChildStdin, ChildStdout};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{RecvTimeoutError, Sender, TrySendError, bounded};
use parking_lot::{Condvar, Mutex};
use rustix::event::PollFlags;
use rustix::pipe::{PipeFlags, pipe_with};

use crate::command::{Command, CommandResult};
use crate::config::Limits;
use crate::control::codec::{ControlFrame, parse_control_line};
use crate::control::events::Event;
use crate::control::stream::{EventOptions, EventStream};
use crate::error::{Error, Result};
use crate::executor::{read_pipe, set_nonblocking, terminate, timed_out, wait_for_io};
use crate::handles::PaneId;

// Upper bound on one idle poll; the wake pipe normally ends the wait first.
const IDLE_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug)]
struct Request {
    nonce: Vec<u8>,
    response_sender: Sender<Result<CommandResult>>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    failed: bool,
    overflow: bool,
}

#[derive(Debug)]
struct Subscriber {
    sender: Sender<Event>,
    pane_id: Option<PaneId>,
    lost: Arc<AtomicBool>,
}

// tmux's `no-output` client flag suppresses every pane, even ones enabled with
// `refresh-client -A`, so enabling one pane clears the flag and filters the rest here.
#[derive(Debug)]
struct OutputPolicy {
    native_off: bool,
    selective: bool,
    panes: HashMap<PaneId, bool>,
}

impl OutputPolicy {
    fn allows(&self, pane_id: &PaneId) -> bool {
        return self.panes.get(pane_id).copied().unwrap_or(!self.selective);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockId {
    timestamp: u64,
    number: u64,
    flags: u32,
}

#[derive(Debug)]
struct Block {
    id: BlockId,
    data: Vec<u8>,
    overflow: bool,
}

// The worker owns only State. Dispatcher is owned exclusively by connection handles,
// so the final connection drop can cancel the worker without an Arc ownership cycle.
#[derive(Debug)]
pub(crate) struct Dispatcher {
    state: Arc<State>,
    worker: Mutex<Option<JoinHandle<Result<()>>>>,
}

#[derive(Debug)]
struct State {
    // Lock order: `stdin` before `pending`, so queue order always matches write order.
    stdin: Mutex<Option<ChildStdin>>,
    pending: Mutex<VecDeque<Request>>,
    subscribers: Mutex<Vec<Subscriber>>,
    output: Mutex<OutputPolicy>,
    output_change: Mutex<()>,
    // Write end of the reader's wake pipe; dropping it wakes a reader blocked in poll.
    wake: Mutex<Option<OwnedFd>>,
    closed: AtomicBool,
    child_pid: u32,
    next_nonce: AtomicU64,
    ready: (Mutex<Option<Result<()>>>, Condvar),
    limits: Limits,
}

impl Dispatcher {
    pub(crate) fn spawn(mut child: Child, limits: Limits, no_output: bool) -> Result<Arc<Self>> {
        let pipes = (|| {
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| return Error::Protocol("missing control stdin".to_string()))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| return Error::Protocol("missing control stdout".to_string()))?;
            let stderr = child
                .stderr
                .take()
                .ok_or_else(|| return Error::Protocol("missing control stderr".to_string()))?;
            set_nonblocking(&stdin)?;
            set_nonblocking(&stdout)?;
            set_nonblocking(&stderr)?;

            return Ok((stdin, stdout, stderr));
        })();
        let pipes = pipes.and_then(|pipes| {
            let (wake_reader, wake_writer) =
                pipe_with(PipeFlags::CLOEXEC).map_err(|error| return Error::Io(error.into()))?;
            return Ok((pipes, wake_reader, wake_writer));
        });
        let ((stdin, stdout, stderr), wake_reader, wake_writer) = match pipes {
            Ok(pipes) => pipes,
            Err(error) => {
                terminate(&mut child)?;
                return Err(error);
            }
        };
        let state = Arc::new(State {
            stdin: Mutex::new(Some(stdin)),
            pending: Mutex::new(VecDeque::new()),
            subscribers: Mutex::new(Vec::new()),
            output: Mutex::new(OutputPolicy {
                native_off: no_output,
                selective: no_output,
                panes: HashMap::new(),
            }),
            output_change: Mutex::new(()),
            wake: Mutex::new(Some(wake_writer)),
            closed: AtomicBool::new(false),
            child_pid: child.id(),
            next_nonce: AtomicU64::new(0),
            ready: (Mutex::new(None), Condvar::new()),
            limits,
        });
        let worker_state = Arc::clone(&state);
        let worker = thread::spawn(move || {
            return worker_state.run_reader_loop(stdout, stderr, &wake_reader, child);
        });
        let dispatcher = Arc::new(Self {
            state,
            worker: Mutex::new(Some(worker)),
        });
        let start = Instant::now();

        let startup = {
            let (lock, cvar) = &dispatcher.state.ready;

            let mut ready = lock.lock();
            loop {
                if let Some(result) = ready.take() {
                    break result;
                }
                let Some(remaining) = limits.command_timeout.checked_sub(start.elapsed()) else {
                    break Err(timed_out());
                };
                if cvar.wait_for(&mut ready, remaining).timed_out() {
                    break Err(timed_out());
                }
            }
        };
        if let Err(error) = startup {
            dispatcher.close()?;
            return Err(error);
        }
        return Ok(dispatcher);
    }

    pub(crate) fn child_pid(&self) -> u32 {
        return self.state.child_pid;
    }

    pub(crate) fn is_closed(&self) -> bool {
        return self.state.is_closed();
    }

    pub(crate) fn subscribe(&self, opts: &EventOptions) -> Result<EventStream> {
        return self.state.subscribe(opts);
    }

    pub(crate) fn send_command(&self, cmd: &Command) -> Result<CommandResult> {
        return self.state.send_command(cmd);
    }

    pub(crate) fn set_pane_output(&self, pane_id: &PaneId, enabled: bool) -> Result<()> {
        let _serial = self.state.output_change.lock();
        let initialize = enabled && self.state.output.lock().native_off;

        let mut actions = Vec::new();

        if initialize {
            let listing = self.send_command(&Command::with_args(
                "list-panes",
                &["-a", "-F", "#{pane_id}"],
            )?)?;
            for other in listing.stdout_str()?.lines() {
                if other != pane_id.as_str() {
                    actions.push("-A".to_string());
                    actions.push(format!("{other}:off"));
                }
            }
        }

        let state = if enabled { "on" } else { "off" };

        actions.push("-A".to_string());
        actions.push(format!("{}:{state}", pane_id.as_str()));
        let refresh = Command::with_args("refresh-client", &actions)?;

        let previous = self
            .state
            .output
            .lock()
            .panes
            .insert(pane_id.clone(), enabled);
        if let Err(error) = self.send_command(&refresh) {
            let mut output = self.state.output.lock();

            match previous {
                Some(previous) => output.panes.insert(pane_id.clone(), previous),
                None => output.panes.remove(pane_id),
            };

            return Err(error);
        }

        if initialize {
            self.send_command(&Command::with_args(
                "refresh-client",
                &["-f", "!no-output"],
            )?)?;
            self.state.output.lock().native_off = false;
        }
        return Ok(());
    }

    pub(crate) fn close(&self) -> Result<()> {
        self.state.request_close();

        let start = Instant::now();
        let timeout = Duration::from_secs(3);
        let mut worker = self
            .worker
            .try_lock_for(timeout)
            .ok_or(Error::ShutdownIncomplete)?;
        while worker
            .as_ref()
            .is_some_and(|handle| return !handle.is_finished())
        {
            if start.elapsed() >= timeout {
                return Err(Error::ShutdownIncomplete);
            }
            thread::sleep(Duration::from_millis(2));
        }

        if let Some(handle) = worker.take() {
            #[expect(
                clippy::map_err_ignore,
                reason = "the control worker panic payload can contain private command input and must not cross the connection boundary"
            )]
            return handle
                .join()
                .map_err(|_| return Error::Io(IoError::other("control worker panicked")))?;
        }
        return Ok(());
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        // Nonblocking fallback: the worker owns and reaps the child after cancellation.
        // Call close() to wait for completion and observe shutdown errors.
        self.state.request_close();
    }
}

impl State {
    fn is_closed(&self) -> bool {
        return self.closed.load(Ordering::SeqCst);
    }

    fn request_close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // Closing the write end wakes a reader blocked in poll.
        drop(self.wake.lock().take());
    }

    fn subscribe(&self, opts: &EventOptions) -> Result<EventStream> {
        let capacity = if opts.capacity == 0 {
            256
        } else {
            opts.capacity
        };
        let (sender, receiver) = bounded(capacity);
        let lost = Arc::new(AtomicBool::new(false));
        let mut subscribers = self.subscribers.lock();

        if self.is_closed() {
            return Err(Error::Closed);
        }
        subscribers.push(Subscriber {
            sender,
            pane_id: opts.pane_id.clone(),
            lost: Arc::clone(&lost),
        });

        return Ok(EventStream::new(receiver, lost));
    }

    fn next_nonce(&self) -> Vec<u8> {
        let counter = self.next_nonce.fetch_add(1, Ordering::Relaxed);
        return format!("rstmux-nonce-{}-{counter}", process::id()).into_bytes();
    }

    fn send_command(&self, cmd: &Command) -> Result<CommandResult> {
        let nonce = self.next_nonce();
        let mut wire = cmd.to_control_line()?.into_bytes();
        wire.extend_from_slice(b"\ndisplay-message -p ");
        wire.extend_from_slice(&nonce);
        wire.push(b'\n');

        if wire.len() > self.limits.input_bytes {
            return Err(Error::InputLimit);
        }
        let start = Instant::now();
        let (sender, receiver) = bounded(1);
        {
            let mut stdin = self.stdin.lock();
            {
                let mut pending = self.pending.lock();

                if self.is_closed() {
                    return Err(Error::Closed);
                }
                pending.push_back(Request {
                    nonce,
                    response_sender: sender,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                    failed: false,
                    overflow: false,
                });
            }

            if let Err(error) = self.write_command(stdin.as_mut(), &wire, start) {
                // A partial line leaves the wire unusable for later commands.
                self.request_close();
                return Err(error);
            }
        }

        match receiver.recv_timeout(self.limits.command_timeout.saturating_sub(start.elapsed())) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Closed),
            // The request stays queued so its late response is consumed and discarded,
            // keeping later responses aligned.
            Err(RecvTimeoutError::Timeout) => return Err(timed_out()),
        }
    }

    fn write_command(
        &self,
        stdin: Option<&mut ChildStdin>,
        command: &[u8],
        start: Instant,
    ) -> Result<()> {
        let writer = stdin.ok_or(Error::Closed)?;

        let mut remaining = command;
        while !remaining.is_empty() {
            if self.is_closed() {
                return Err(Error::Closed);
            }
            if start.elapsed() >= self.limits.command_timeout {
                return Err(timed_out());
            }
            match writer.write(remaining) {
                Ok(0) => {
                    return Err(Error::Io(IoError::new(
                        ErrorKind::WriteZero,
                        "control stdin closed",
                    )));
                }
                Ok(count) => {
                    remaining = remaining.get(count..).ok_or_else(|| {
                        return Error::Io(IoError::new(
                            ErrorKind::InvalidData,
                            "control writer reported an invalid byte count",
                        ));
                    })?;
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) =>
                {
                    let remaining = self.limits.command_timeout.saturating_sub(start.elapsed());
                    wait_for_io(&[Some((writer.as_fd(), PollFlags::OUT))], remaining)?;
                }
                Err(error) => return Err(Error::Io(error)),
            }
        }
        return Ok(());
    }

    // A subscriber that cannot keep up is disconnected and marked lost instead of
    // blocking the reader, which would stall every command on this connection.
    fn broadcast_event(&self, event: &Event) {
        if let Event::Output { pane_id, .. } | Event::ExtendedOutput { pane_id, .. } = event
            && !self.output.lock().allows(pane_id)
        {
            return;
        }
        self.subscribers.lock().retain(|subscriber| {
            if let (Some(filter), Some(pane_id)) = (&subscriber.pane_id, event.pane_id())
                && filter != pane_id
            {
                return true;
            }
            match subscriber.sender.try_send(event.clone()) {
                Ok(()) => return true,
                Err(TrySendError::Full(_)) => {
                    subscriber.lost.store(true, Ordering::SeqCst);
                    return false;
                }
                Err(TrySendError::Disconnected(_)) => return false,
            }
        });
    }

    fn fail_pending(&self, error: &Error) {
        for request in self.pending.lock().drain(..) {
            // A disconnected receiver means the waiting caller has already gone away.
            drop(request.response_sender.send(Err(clone_error(error))));
        }
    }

    fn run_reader_loop(
        &self,
        stdout: ChildStdout,
        stderr: ChildStderr,
        wake: &OwnedFd,
        mut child: Child,
    ) -> Result<()> {
        let mut ready = false;
        let result = self.read_frames(stdout, stderr, wake, &mut ready);
        self.request_close();
        drop(self.stdin.lock().take());
        let cleanup = terminate(&mut child);
        self.subscribers.lock().clear();
        let error = match &result {
            Err(error) => clone_error(error),
            Ok(()) => Error::Closed,
        };
        if !ready {
            *self.ready.0.lock() = Some(Err(error));
            self.ready.1.notify_all();
            return cleanup;
        }

        let had_pending = !self.pending.lock().is_empty();
        self.fail_pending(&error);

        if !had_pending {
            result?;
        }
        return cleanup;
    }

    fn finish_block(&self, block: Block, failed: bool, ready: &mut bool) -> Result<()> {
        if !*ready {
            if failed {
                return Err(Error::CommandFailed {
                    command: "open control".to_string(),
                    exit_code: Some(1),
                    stderr: String::from_utf8_lossy(&block.data).into_owned(),
                });
            }
            *ready = true;
            *self.ready.0.lock() = Some(Ok(()));
            self.ready.1.notify_all();
            return Ok(());
        }

        // Blocks without the client flag belong to commands this client did not send.
        if block.id.flags == 0 {
            return Ok(());
        }
        let mut pending = self.pending.lock();
        let Some(request) = pending.front_mut() else {
            return Ok(());
        };

        if !failed
            && block.data.len() == request.nonce.len().saturating_add(1)
            && block.data.starts_with(&request.nonce)
        {
            let Some(request) = pending.pop_front() else {
                return Ok(());
            };
            drop(pending);

            let sender = request.response_sender.clone();
            // The waiting caller may have disconnected after this response was queued.
            drop(sender.send(complete(request)));
            return Ok(());
        }

        request.overflow |= block.overflow;
        let used = request.stdout.len().saturating_add(request.stderr.len());

        if used.saturating_add(block.data.len()) > self.limits.output_bytes {
            request.overflow = true;
        } else if failed {
            request.failed = true;
            request.stderr.extend_from_slice(&block.data);
        } else {
            request.stdout.extend_from_slice(&block.data);
        }
        return Ok(());
    }

    fn handle_line(&self, line: &[u8], block: &mut Option<Block>, ready: &mut bool) -> Result<()> {
        let now = SystemTime::now();
        if let Some(current) = block {
            match parse_control_line(line, now) {
                Ok(
                    ControlFrame::End {
                        timestamp,
                        number,
                        flags,
                    }
                    | ControlFrame::Error {
                        timestamp,
                        number,
                        flags,
                    },
                ) if current.id
                    == (BlockId {
                        timestamp,
                        number,
                        flags,
                    }) =>
                {
                    let failed = line.starts_with(b"%error ");
                    if let Some(finished) = block.take() {
                        return self.finish_block(finished, failed, ready);
                    }
                    return Ok(());
                }
                // Blocking commands can let notifications interleave with their output.
                // Only recognized notifications are events; any other line, including
                // `%`-prefixed output such as pane IDs, is command output.
                Ok(ControlFrame::Notification(event))
                    if !matches!(event, Event::Unknown { .. }) =>
                {
                    self.publish(event);
                    return Ok(());
                }
                _ => {
                    let size = current
                        .data
                        .len()
                        .saturating_add(line.len())
                        .saturating_add(1);
                    if size > self.limits.output_bytes {
                        current.overflow = true;
                    } else {
                        current.data.extend_from_slice(line);
                        current.data.push(b'\n');
                    }
                    return Ok(());
                }
            }
        }

        match parse_control_line(line, now)? {
            ControlFrame::Begin {
                timestamp,
                number,
                flags,
            } => {
                *block = Some(Block {
                    id: BlockId {
                        timestamp,
                        number,
                        flags,
                    },
                    data: Vec::new(),
                    overflow: false,
                });
            }
            ControlFrame::End { .. } | ControlFrame::Error { .. } => {
                return Err(Error::Protocol(
                    "control frame end without matching begin".to_string(),
                ));
            }
            ControlFrame::Notification(event) => {
                let exiting = matches!(event, Event::Exit { .. });
                self.publish(event);

                if exiting {
                    self.request_close();
                }
            }
            // Output outside a block (for example `run-shell` output or the `-CC`
            // terminator) is not attributable to a request.
            ControlFrame::Data(_) => {}
        }
        return Ok(());
    }

    fn publish(&self, event: Event) {
        self.broadcast_event(&event);
    }

    fn read_frames(
        &self,
        stdout: ChildStdout,
        stderr: ChildStderr,
        wake: &OwnedFd,
        ready: &mut bool,
    ) -> Result<()> {
        let mut stdout = Some(stdout);
        let mut stderr = Some(stderr);
        let mut lines = Vec::new();
        let mut diagnostics = Vec::new();

        let mut block = None;

        while !self.is_closed() {
            let mut progress = read_pipe(&mut stdout, &mut lines, self.limits.output_bytes)?;
            progress |= read_pipe(&mut stderr, &mut diagnostics, self.limits.output_bytes)?;

            if *ready {
                // Diagnostics only explain startup failures; do not accumulate them forever.
                diagnostics.clear();
            }

            let mut consumed = 0;

            while consumed < lines.len() {
                let remainder = lines.get(consumed..).ok_or_else(|| {
                    return Error::Protocol("invalid control frame offset".to_string());
                })?;
                let Some(end) = remainder.iter().position(|byte| return *byte == b'\n') else {
                    break;
                };
                let line = remainder.get(..end).ok_or_else(|| {
                    return Error::Protocol("invalid control frame length".to_string());
                })?;
                let line = line.strip_prefix(b"\x1bP1000p").unwrap_or(line);
                consumed = consumed.saturating_add(end).saturating_add(1);
                self.handle_line(line, &mut block, ready)?;

                if self.is_closed() {
                    return Ok(());
                }
            }
            lines.drain(..consumed);
            if stdout.is_none() {
                if !lines.is_empty() || block.is_some() {
                    return Err(Error::Protocol("truncated control frame".to_string()));
                }
                if !*ready && !diagnostics.is_empty() {
                    return Err(Error::CommandFailed {
                        command: "open control".to_string(),
                        exit_code: None,
                        stderr: String::from_utf8_lossy(&take(&mut diagnostics)).into_owned(),
                    });
                }
                return Ok(());
            }

            if !progress {
                // Blocks until tmux writes or close() drops the wake pipe's write end.
                wait_for_io(
                    &[
                        stdout
                            .as_ref()
                            .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                        stderr
                            .as_ref()
                            .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                        Some((wake.as_fd(), PollFlags::IN)),
                    ],
                    IDLE_WAIT,
                )?;
            }
        }
        return Ok(());
    }
}

fn complete(request: Request) -> Result<CommandResult> {
    if request.overflow {
        return Err(Error::OutputLimit);
    }
    if request.failed {
        return Err(Error::CommandFailed {
            command: "control command".to_string(),
            exit_code: Some(1),
            stderr: String::from_utf8_lossy(&request.stderr).into_owned(),
        });
    }
    return Ok(CommandResult {
        stdout: request.stdout,
        stderr: request.stderr,
        exit_code: Some(0),
    });
}

// Connection failures fan out to every queued request; `Error` is not `Clone`
// because it can own an `io::Error`, so I/O causes are reproduced by kind.
fn clone_error(error: &Error) -> Error {
    return match error {
        Error::Io(io) => Error::Io(IoError::new(io.kind(), io.to_string())),
        Error::Protocol(message) => Error::Protocol(message.clone()),
        Error::OutputLimit => Error::OutputLimit,
        Error::Timeout => Error::Timeout,
        Error::CommandFailed {
            command,
            exit_code,
            stderr,
        } => Error::CommandFailed {
            command: command.clone(),
            exit_code: *exit_code,
            stderr: stderr.clone(),
        },
        _ => Error::Closed,
    };
}

#[cfg(test)]
mod tests {
    use std::process::{Command as StdCommand, Stdio};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant, SystemTime};

    use rustix::io::Errno;
    use rustix::process::{Pid, WaitOptions, waitpid};

    use super::Dispatcher;
    use crate::command::Command;
    use crate::config::Limits;
    use crate::control::codec::{ControlFrame, parse_control_line};
    use crate::control::{ControlOptions, Event, EventOptions, RecvError};
    use crate::error::{Error, Result};
    use crate::handles::PaneId;
    use crate::testing::TmuxTestServer;

    fn scripted_dispatcher(script: &str, limits: Limits) -> Result<Arc<Dispatcher>> {
        let child = StdCommand::new("/bin/sh")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        return Dispatcher::spawn(child, limits, false);
    }

    #[test]
    fn close_reaps_an_unresponsive_child() {
        let dispatcher = scripted_dispatcher(
            "printf '%s\\n' '%begin 1 1 0' '%end 1 1 0'; exec sleep 2",
            Limits::default(),
        )
        .unwrap();
        let pid = Pid::from_raw(i32::try_from(dispatcher.child_pid()).unwrap()).unwrap();
        let start = Instant::now();

        dispatcher.close().unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(matches!(
            waitpid(Some(pid), WaitOptions::NOHANG),
            Err(Errno::CHILD)
        ));
    }

    #[test]
    fn startup_timeout_reaps_the_child() {
        let child = StdCommand::new("/bin/sh")
            .args(["-c", "exec sleep 2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = Pid::from_raw(i32::try_from(child.id()).unwrap()).unwrap();
        let start = Instant::now();
        let result = Dispatcher::spawn(
            child,
            Limits {
                command_timeout: Duration::from_millis(50),
                ..Limits::default()
            },
            false,
        );
        assert!(matches!(result, Err(Error::Timeout)));
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(matches!(
            waitpid(Some(pid), WaitOptions::NOHANG),
            Err(Errno::CHILD)
        ));
    }

    #[test]
    fn malformed_protocol_reaches_the_waiting_caller() {
        let result = scripted_dispatcher(
            "printf '%s\\n' '%begin bad 1 0'; exec sleep 2",
            Limits::default(),
        );
        assert!(matches!(result, Err(Error::Protocol(_))));
        let dispatcher = scripted_dispatcher(
            "printf '%s\\n' '%begin 1 1 0' '%end 1 1 0'; read -r command; printf '%s\\n' '%begin bad 2 1'; exec sleep 2",
            Limits::default(),
        ).unwrap();
        let result = dispatcher.send_command(&Command::new("display-message").unwrap());
        assert!(matches!(result, Err(Error::Protocol(_))));
        dispatcher.close().unwrap();
    }

    #[test]
    fn close_reports_unobserved_worker_errors() {
        let dispatcher = scripted_dispatcher(
            "printf '%s\\n' '%begin 1 1 0' '%end 1 1 0' '%begin bad 2 1'; exec sleep 2",
            Limits::default(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !dispatcher.is_closed() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(matches!(dispatcher.close(), Err(Error::Protocol(_))));
    }

    #[test]
    fn command_timeout_closes_the_connection() {
        let dispatcher = scripted_dispatcher(
            "printf '%s\\n' '%begin 1 1 0' '%end 1 1 0'; exec sleep 2",
            Limits {
                command_timeout: Duration::from_millis(100),
                ..Limits::default()
            },
        )
        .unwrap();
        let command = Command::with_args("display-message", &["x".repeat(256 * 1024)]).unwrap();
        let start = Instant::now();
        assert!(matches!(
            dispatcher.send_command(&command),
            Err(Error::Timeout)
        ));
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(dispatcher.is_closed());
        dispatcher.close().unwrap();
    }

    #[test]
    fn subscriptions_filter_all_pane_events_and_keep_global_events() {
        let server = TmuxTestServer::new().unwrap();
        let session = server.require_session("fixture").unwrap();
        let conn = server
            .open_control(
                session.id(),
                ControlOptions {
                    pane_output: true,
                    ..ControlOptions::default()
                },
            )
            .unwrap();
        let filtered = conn
            .events(EventOptions {
                pane_id: Some(PaneId::new("%12345").unwrap()),
                ..Default::default()
            })
            .unwrap();
        let unfiltered = conn.events(EventOptions::default()).unwrap();
        // Synthetic IDs and timestamps distinguish test notifications from live tmux output.
        let received = SystemTime::UNIX_EPOCH;
        let notifications = [
            "%continue %12345",
            "%continue %67890",
            "%extended-output %12345 1 : first",
            "%extended-output %67890 1 : second",
            "%output %12345 first",
            "%output %67890 second",
            "%pane-mode-changed %12345",
            "%pane-mode-changed %67890",
            "%pause %12345",
            "%pause %67890",
            "%window-pane-changed @0 %12345",
            "%window-pane-changed @0 %67890",
            "%subscription-changed test $0 @0 0 %12345 : first",
            "%subscription-changed test $0 @0 0 %67890 : second",
            "%subscription-changed global $0 - - - : value",
            "%sessions-changed",
            "%window-renamed @0 renamed",
            "%unknown-event payload",
            "%exit test-finished",
        ];
        let mut expected_filtered = Vec::new();

        let mut expected_all = Vec::new();

        for notification in notifications {
            let ControlFrame::Notification(event) =
                parse_control_line(notification.as_bytes(), received).unwrap()
            else {
                panic!("expected a notification: {notification}");
            };
            if !notification.contains("%67890") {
                expected_filtered.push(event.clone());
            }
            expected_all.push(event.clone());
            conn.dispatcher.state.broadcast_event(&event);
        }

        conn.close().unwrap();
        let actual_filtered: Vec<_> = filtered
            .into_iter()
            .filter(|event| return event.received() == received)
            .collect();
        let actual_all: Vec<_> = unfiltered
            .into_iter()
            .filter(|event| return event.received() == received)
            .collect();
        assert_eq!(actual_filtered, expected_filtered);
        assert_eq!(actual_all, expected_all);
    }

    #[test]
    fn overflowing_subscriber_is_dropped_without_blocking_commands() {
        let server = TmuxTestServer::new().unwrap();
        let session = server.require_session("fixture").unwrap();
        let conn = server
            .open_control(session.id(), ControlOptions::default())
            .unwrap();
        let slow = conn
            .events(EventOptions {
                capacity: 1,
                pane_id: None,
            })
            .unwrap();
        let sync = conn
            .send_command(&Command::with_args("display-message", &["-p", "synced"]).unwrap())
            .unwrap();
        assert_eq!(sync.stdout, b"synced\n");
        while slow.recv_timeout(Duration::from_millis(20)).is_ok() {}

        let first = Event::ConfigError {
            error: "queued".to_string(),
            received: SystemTime::UNIX_EPOCH,
        };
        conn.dispatcher.state.broadcast_event(&first);
        conn.dispatcher.state.broadcast_event(&Event::ConfigError {
            error: "overflow".to_string(),
            received: SystemTime::UNIX_EPOCH,
        });

        let start = Instant::now();
        let result = conn
            .send_command(&Command::with_args("display-message", &["-p", "alive"]).unwrap())
            .unwrap();
        assert_eq!(result.stdout, b"alive\n");
        assert!(start.elapsed() < Duration::from_secs(2));

        assert!(slow.events_lost());
        assert_eq!(slow.recv(), Ok(first));
        assert_eq!(slow.recv(), Err(RecvError::EventsLost));
        conn.close().unwrap();
    }
}
