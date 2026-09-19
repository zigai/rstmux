//! Background dispatcher for interactive tmux control mode connections.

use std::io::{Error as IoError, ErrorKind, Write};
use std::mem::take;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, select_biased};
use parking_lot::{Condvar, Mutex};

use crate::command::{Command, CommandResult};
use crate::config::Limits;
use crate::control::codec::{ControlFrame, parse_control_line};
use crate::control::events::Event;
use crate::control::stream::{EventOptions, EventStream};
use crate::error::{Error, Result};
use crate::executor::{read_pipe, set_nonblocking, terminate, timed_out};
use crate::handles::PaneId;

#[derive(Debug)]
struct Request {
    response_sender: Sender<Result<CommandResult>>,
}

#[derive(Debug)]
struct Subscriber {
    sender: Sender<Event>,
    pane_id: Option<PaneId>,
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
    stdin: Mutex<Option<ChildStdin>>,
    pending_request: Mutex<Option<Request>>,
    subscribers: Mutex<Vec<Subscriber>>,
    shutdown_sender: Mutex<Option<Sender<()>>>,
    shutdown_receiver: Receiver<()>,
    closed: AtomicBool,
    child_pid: u32,
    ready: (Mutex<Option<Result<()>>>, Condvar),
    limits: Limits,
}

impl Dispatcher {
    pub(crate) fn spawn(mut child: Child, limits: Limits) -> Result<Arc<Self>> {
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
        let (stdin, stdout, stderr) = match pipes {
            Ok(pipes) => pipes,
            Err(error) => {
                terminate(&mut child)?;
                return Err(error);
            }
        };
        let (shutdown_sender, shutdown_receiver) = bounded(0);
        let state = Arc::new(State {
            stdin: Mutex::new(Some(stdin)),
            pending_request: Mutex::new(None),
            subscribers: Mutex::new(Vec::new()),
            shutdown_sender: Mutex::new(Some(shutdown_sender)),
            shutdown_receiver,
            closed: AtomicBool::new(false),
            child_pid: child.id(),
            ready: (Mutex::new(None), Condvar::new()),
            limits,
        });
        let worker_state = Arc::clone(&state);
        let worker =
            thread::spawn(move || return worker_state.run_reader_loop(stdout, stderr, child));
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
        // Wake an event broadcast blocked by backpressure before worker cleanup takes its lock.
        drop(self.shutdown_sender.lock().take());
    }

    fn subscribe(&self, opts: &EventOptions) -> Result<EventStream> {
        let capacity = if opts.capacity == 0 {
            256
        } else {
            opts.capacity
        };
        let (sender, receiver) = bounded(capacity);
        let mut subscribers = self.subscribers.lock();
        if self.is_closed() {
            return Err(Error::Closed);
        }
        subscribers.push(Subscriber {
            sender,
            pane_id: opts.pane_id.clone(),
        });
        return Ok(EventStream::new(receiver));
    }

    fn send_command(&self, cmd: &Command) -> Result<CommandResult> {
        let mut command = cmd.to_control_line()?.into_bytes();
        command.push(b'\n');
        if command.len() > self.limits.input_bytes {
            return Err(Error::InputLimit);
        }
        let start = Instant::now();
        let (sender, receiver) = bounded(1);
        {
            let mut pending = self.pending_request.lock();
            if self.is_closed() {
                return Err(Error::Closed);
            }
            if pending.is_some() {
                return Err(Error::ResourceLimit(
                    "concurrent command already in flight on control connection".to_string(),
                ));
            }
            *pending = Some(Request {
                response_sender: sender,
            });
        }
        if let Err(error) = self.write_command(&command, start) {
            self.request_close();
            self.pending_request.lock().take();
            return Err(error);
        }
        match receiver.recv_timeout(self.limits.command_timeout.saturating_sub(start.elapsed())) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Closed),
            Err(RecvTimeoutError::Timeout) => {
                // A late response cannot safely be assigned to a subsequent command.
                self.request_close();
                return Err(timed_out());
            }
        }
    }

    fn write_command(&self, command: &[u8], start: Instant) -> Result<()> {
        let mut stdin = self.stdin.lock();
        let writer = stdin.as_mut().ok_or(Error::Closed)?;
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
                    remaining = remaining
                        .get(count..)
                        .ok_or_else(|| return Error::Protocol("invalid write length".to_string()))?
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) =>
                {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(error) => return Err(Error::Io(error)),
            }
        }
        return Ok(());
    }

    fn broadcast_event(&self, event: Event) {
        self.subscribers.lock().retain(|subscriber| {
            if let (Some(filter), Some(pane_id)) = (&subscriber.pane_id, event.pane_id()) {
                if filter != pane_id {
                    return true;
                }
            }
            select_biased! {
                recv(self.shutdown_receiver) -> _ => return false,
                send(subscriber.sender, event.clone()) -> result => return result.is_ok(),
            }
        });
    }

    fn run_reader_loop(
        &self,
        stdout: ChildStdout,
        stderr: ChildStderr,
        mut child: Child,
    ) -> Result<()> {
        let mut ready = false;
        let result = self.read_frames(stdout, stderr, &mut ready);
        self.request_close();
        drop(self.stdin.lock().take());
        let cleanup = terminate(&mut child);
        self.subscribers.lock().clear();
        if !ready {
            let error = match result {
                Err(error) => error,
                Ok(()) => Error::Closed,
            };
            *self.ready.0.lock() = Some(Err(error));
            self.ready.1.notify_all();
        } else if let Some(request) = self.pending_request.lock().take() {
            let error = match result {
                Err(error) => error,
                Ok(()) => Error::Closed,
            };
            let _ = request.response_sender.send(Err(error));
        } else {
            result?;
        }
        return cleanup;
    }

    fn read_frames(
        &self,
        stdout: ChildStdout,
        stderr: ChildStderr,
        ready: &mut bool,
    ) -> Result<()> {
        let mut stdout = Some(stdout);
        let mut stderr = Some(stderr);
        let mut lines = Vec::new();
        let mut diagnostics = Vec::new();
        let mut current_stdout = Vec::new();
        let mut in_command = false;
        while !self.is_closed() {
            let mut progress = read_pipe(&mut stdout, &mut lines, self.limits.output_bytes)?;
            progress |= read_pipe(&mut stderr, &mut diagnostics, self.limits.output_bytes)?;
            let mut consumed = 0;
            while let Some(remainder) = lines.get(consumed..) {
                let Some(end) = remainder.iter().position(|byte| return *byte == b'\n') else {
                    break;
                };
                let line = remainder
                    .get(..end)
                    .ok_or_else(|| return Error::Protocol("invalid line boundary".to_string()))?;
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                let line = line.strip_prefix(b"\x1bP1000p").unwrap_or(line);
                consumed = consumed.saturating_add(end).saturating_add(1);
                match parse_control_line(line, SystemTime::now())? {
                    ControlFrame::Begin { .. } => {
                        in_command = true;
                        current_stdout.clear();
                    }
                    ControlFrame::End { .. } => {
                        in_command = false;
                        if !*ready {
                            *ready = true;
                            *self.ready.0.lock() = Some(Ok(()));
                            self.ready.1.notify_all();
                        } else if let Some(request) = self.pending_request.lock().take() {
                            let _ = request.response_sender.send(Ok(CommandResult {
                                stdout: take(&mut current_stdout),
                                stderr: Vec::new(),
                                exit_code: Some(0),
                            }));
                        }
                    }
                    ControlFrame::Error { .. } => {
                        in_command = false;
                        let error = Error::CommandFailed {
                            command: "control command".to_string(),
                            exit_code: Some(1),
                            stderr: String::from_utf8_lossy(&current_stdout).into_owned(),
                        };
                        current_stdout.clear();
                        if !*ready {
                            return Err(error);
                        }
                        if let Some(request) = self.pending_request.lock().take() {
                            let _ = request.response_sender.send(Err(error));
                        }
                    }
                    ControlFrame::Data(bytes) => {
                        if in_command {
                            if current_stdout
                                .len()
                                .saturating_add(bytes.len())
                                .saturating_add(1)
                                > self.limits.output_bytes
                            {
                                return Err(Error::OutputLimit);
                            }
                            current_stdout.extend_from_slice(&bytes);
                            current_stdout.push(b'\n');
                        }
                    }
                    ControlFrame::Notification(event) => {
                        let exiting = matches!(event, Event::Exit { .. });
                        self.broadcast_event(event);
                        if exiting {
                            return Ok(());
                        }
                    }
                }
                if self.is_closed() {
                    return Ok(());
                }
            }
            lines.drain(..consumed);
            if stdout.is_none() {
                if !lines.is_empty() {
                    return Err(Error::Protocol("truncated control frame".to_string()));
                }
                if !*ready && !diagnostics.is_empty() {
                    return Err(Error::CommandFailed {
                        command: "open control".to_string(),
                        exit_code: None,
                        stderr: String::from_utf8_lossy(&diagnostics).into_owned(),
                    });
                }
                return Ok(());
            }
            if !progress {
                // Cancellation wakes idle reads promptly without waiting for tmux output.
                if self
                    .shutdown_receiver
                    .recv_timeout(Duration::from_millis(2))
                    != Err(RecvTimeoutError::Timeout)
                {
                    return Ok(());
                }
            }
        }
        return Ok(());
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::process::{Command as StdCommand, Stdio};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant, SystemTime};

    use crossbeam_channel::{RecvTimeoutError, bounded};
    use rustix::io::Errno;
    use rustix::process::{Pid, WaitOptions, waitpid};

    use super::Dispatcher;
    use crate::command::Command;
    use crate::config::Limits;
    use crate::control::codec::{ControlFrame, parse_control_line};
    use crate::control::{ControlOptions, Event, EventOptions};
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
        return Dispatcher::spawn(child, limits);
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
        );
        assert!(matches!(result, Err(Error::Io(error)) if error.kind() == ErrorKind::TimedOut));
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
        assert!(
            matches!(dispatcher.send_command(&command), Err(Error::Io(error)) if error.kind() == ErrorKind::TimedOut)
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(dispatcher.is_closed());
        dispatcher.close().unwrap();
    }

    #[test]
    fn subscriptions_filter_all_pane_events_and_keep_global_events() {
        let server = TmuxTestServer::new().unwrap();
        let session = server.require_session("fixture").unwrap();
        let conn = server
            .open_control(&session, ControlOptions::default())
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
            conn.dispatcher.state.broadcast_event(event);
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
    fn close_interrupts_full_event_queue() {
        let server = TmuxTestServer::new().unwrap();
        let session = server.require_session("fixture").unwrap();
        let conn = server
            .open_control(&session, ControlOptions::default())
            .unwrap();
        let dispatcher = Arc::clone(&conn.dispatcher.state);
        let (sender, receiver) = bounded(1);
        let queued_event = Event::ConfigError {
            error: "queued before shutdown".to_string(),
            received: SystemTime::now(),
        };
        sender.send(queued_event.clone()).unwrap();
        dispatcher.subscribers.lock().push(super::Subscriber {
            sender,
            pane_id: None,
        });

        let broadcaster = Arc::clone(&dispatcher);
        let delivery = thread::spawn(move || {
            broadcaster.broadcast_event(Event::ConfigError {
                error: "blocked by full queue".to_string(),
                received: SystemTime::now(),
            });
        });
        // Force shutdown to overlap a broadcast holding the subscriber lock.
        let deadline = Instant::now() + Duration::from_secs(3);
        while dispatcher.subscribers.try_lock().is_some() && Instant::now() < deadline {
            thread::yield_now();
        }
        let delivery_blocked = dispatcher.subscribers.try_lock().is_none();

        let (finished_sender, finished_receiver) = bounded(1);
        let closing_conn = conn.clone();
        let closer = thread::spawn(move || {
            finished_sender.send(closing_conn.close()).unwrap();
        });
        let closed = finished_receiver.recv_timeout(Duration::from_secs(3));
        // Release backpressure even if shutdown failed, so worker threads can be joined.
        let queued = receiver.recv_timeout(Duration::from_secs(3));
        delivery.join().unwrap();
        closer.join().unwrap();

        assert!(delivery_blocked, "broadcast did not reach the full queue");
        closed.unwrap().unwrap();
        assert_eq!(queued.unwrap(), queued_event);
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(3)),
            Err(RecvTimeoutError::Disconnected)
        );
        assert!(conn.is_closed());
    }
}
