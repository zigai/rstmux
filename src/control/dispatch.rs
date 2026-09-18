//! Background dispatcher for interactive tmux control mode connections.

use std::io::{BufRead, BufReader, Write};
use std::mem::take;
use std::process::{Child, ChildStdin, ChildStdout};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use crate::command::{Command, CommandResult};
use crate::control::codec::{ControlFrame, parse_control_line};
use crate::control::events::Event;
use crate::control::stream::{EventOptions, EventStream};
use crate::error::{Error, Result};

#[derive(Debug)]
struct Request {
    response_sender: Sender<Result<CommandResult>>,
}

#[derive(Debug)]
pub(crate) struct Dispatcher {
    stdin: Mutex<ChildStdin>,
    pending_request: Mutex<Option<Request>>,
    subscribers: Mutex<Vec<Sender<Event>>>,
    closed: AtomicBool,
    child_pid: u32,
    ready: (Mutex<bool>, Condvar),
    _reader_thread: Option<JoinHandle<()>>,
}

impl Dispatcher {
    pub(crate) fn spawn(mut child: Child) -> Result<Arc<Self>> {
        let child_pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| return Error::Protocol("failed to capture child stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| return Error::Protocol("failed to capture child stdout".to_string()))?;

        let dispatcher = Arc::new(Self {
            stdin: Mutex::new(stdin),
            pending_request: Mutex::new(None),
            subscribers: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            child_pid,
            ready: (Mutex::new(false), Condvar::new()),
            _reader_thread: None,
        });

        let disp_clone = Arc::clone(&dispatcher);
        let reader_thread = thread::spawn(move || {
            disp_clone.run_reader_loop(stdout, child);
        });
        let _ = reader_thread;

        {
            let (lock, cvar) = &dispatcher.ready;
            let mut is_ready = match lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            while !*is_ready {
                let res = cvar.wait_timeout(is_ready, Duration::from_secs(3));
                match res {
                    Ok((g, timeout_res)) => {
                        is_ready = g;
                        if timeout_res.timed_out() {
                            break;
                        }
                    }
                    Err(_) => {
                        break;
                    }
                }
            }
        }

        return Ok(dispatcher);
    }

    #[must_use]
    pub(crate) fn child_pid(&self) -> u32 {
        return self.child_pid;
    }

    pub(crate) fn is_closed(&self) -> bool {
        return self.closed.load(Ordering::SeqCst);
    }

    pub(crate) fn subscribe(&self, _opts: &EventOptions) -> EventStream {
        let (tx, rx) = channel();
        let mut subs = match self.subscribers.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        subs.push(tx);
        return EventStream::new(rx);
    }

    pub(crate) fn send_command(&self, cmd: &Command) -> Result<CommandResult> {
        if self.is_closed() {
            return Err(Error::Closed);
        }

        let (tx, rx) = channel();
        {
            let mut req_lock = match self.pending_request.lock() {
                Ok(r) => r,
                Err(p) => p.into_inner(),
            };
            if req_lock.is_some() {
                return Err(Error::ResourceLimit(
                    "concurrent command already in flight on control connection".to_string(),
                ));
            }
            *req_lock = Some(Request {
                response_sender: tx,
            });
        }

        let cmd_line = cmd.to_control_line()?;
        {
            let mut stdin_lock = match self.stdin.lock() {
                Ok(s) => s,
                Err(p) => p.into_inner(),
            };
            if let Err(e) = writeln!(stdin_lock, "{cmd_line}") {
                let _ = self.pending_request.lock().map(|mut r| return r.take());
                return Err(Error::Io(e));
            }
            let _ = stdin_lock.flush();
        }

        match rx.recv() {
            Ok(result) => return result,
            Err(_) => return Err(Error::Closed),
        }
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let mut stdin_lock = match self.stdin.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        let _ = writeln!(stdin_lock, "detach-client");
        let _ = stdin_lock.flush();
    }

    fn broadcast_event(&self, event: Event) {
        let mut subs = match self.subscribers.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        subs.retain(|tx| return tx.send(event.clone()).is_ok());
    }

    fn run_reader_loop(&self, stdout: ChildStdout, mut child: Child) {
        let mut reader = BufReader::new(stdout);
        let mut line_buf = Vec::new();

        let mut ready_signaled = false;
        let mut in_command = false;
        let mut current_stdout = Vec::new();
        let mut current_stderr = Vec::new();

        while !self.is_closed() {
            line_buf.clear();
            match reader.read_until(b'\n', &mut line_buf) {
                Ok(0) => break, // EOF
                Ok(_) => {
                    let now = SystemTime::now();
                    let trimmed = if line_buf.ends_with(b"\n") {
                        let len = line_buf.len().saturating_sub(1);
                        let sub = line_buf.get(..len).unwrap_or(&[]);
                        if sub.ends_with(b"\r") {
                            let len_r = sub.len().saturating_sub(1);
                            sub.get(..len_r).unwrap_or(&[])
                        } else {
                            sub
                        }
                    } else {
                        line_buf.as_slice()
                    };

                    match parse_control_line(trimmed, now) {
                        Ok(ControlFrame::Begin { .. }) => {
                            in_command = true;
                            current_stdout.clear();
                            current_stderr.clear();
                        }
                        Ok(ControlFrame::End { .. }) => {
                            in_command = false;
                            if !ready_signaled {
                                ready_signaled = true;
                                let (lock, cvar) = &self.ready;
                                if let Ok(mut g) = lock.lock() {
                                    *g = true;
                                    cvar.notify_all();
                                }
                                continue;
                            }
                            let res = Ok(CommandResult {
                                stdout: take(&mut current_stdout),
                                stderr: take(&mut current_stderr),
                                exit_code: Some(0),
                            });
                            if let Some(req) = self
                                .pending_request
                                .lock()
                                .ok()
                                .and_then(|mut r| return r.take())
                            {
                                let _ = req.response_sender.send(res);
                            }
                        }
                        Ok(ControlFrame::Error { .. }) => {
                            in_command = false;
                            let res = Err(Error::CommandFailed {
                                command: "control command".to_string(),
                                exit_code: Some(1),
                                stderr: if current_stderr.is_empty() {
                                    String::from_utf8_lossy(&current_stdout).to_string()
                                } else {
                                    String::from_utf8_lossy(&current_stderr).to_string()
                                },
                            });
                            if let Some(req) = self
                                .pending_request
                                .lock()
                                .ok()
                                .and_then(|mut r| return r.take())
                            {
                                let _ = req.response_sender.send(res);
                            }
                        }
                        Ok(ControlFrame::Data(bytes)) => {
                            if in_command {
                                current_stdout.extend_from_slice(&bytes);
                                current_stdout.push(b'\n');
                            }
                        }
                        Ok(ControlFrame::Notification(event)) => {
                            if matches!(event, Event::Exit { .. }) {
                                self.broadcast_event(event);
                                break;
                            }
                            self.broadcast_event(event);
                        }
                        Err(_) => {}
                    }
                }
                Err(_) => break,
            }
        }

        self.closed.store(true, Ordering::SeqCst);
        if !ready_signaled {
            let (lock, cvar) = &self.ready;
            if let Ok(mut g) = lock.lock() {
                *g = true;
                cvar.notify_all();
            }
        }
        let _ = child.kill();
        let _ = child.wait();

        if let Some(req) = self
            .pending_request
            .lock()
            .ok()
            .and_then(|mut r| return r.take())
        {
            let _ = req.response_sender.send(Err(Error::Closed));
        }
    }
}
