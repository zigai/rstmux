//! Subprocess execution runner with concurrency throttling, timeouts, and byte limits.

use std::collections::HashMap;
use std::io::{Error as IoError, ErrorKind as IoErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as StdCommand, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::command::CommandResult;
use crate::config::Limits;
use crate::error::{Error, Result};

/// Simple counting semaphore for concurrency throttling using standard library primitives.
#[derive(Debug)]
struct Semaphore {
    permits: Mutex<usize>,
    cond: Condvar,
}

impl Semaphore {
    fn new(permits: usize) -> Self {
        return Self {
            permits: Mutex::new(permits),
            cond: Condvar::new(),
        };
    }

    fn acquire(&self) -> SemaphoreGuard<'_> {
        let mut count = match self.permits.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        while *count == 0 {
            count = match self.cond.wait(count) {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
        }

        *count = count.saturating_sub(1);
        return SemaphoreGuard { sem: self };
    }

    fn release(&self) {
        let mut count = match self.permits.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *count = count.saturating_add(1);
        self.cond.notify_one();
    }
}

struct SemaphoreGuard<'sem> {
    sem: &'sem Semaphore,
}

impl Drop for SemaphoreGuard<'_> {
    fn drop(&mut self) {
        self.sem.release();
    }
}

/// Executes tmux subprocesses with enforced resource limits and concurrency throttling.
#[derive(Debug)]
pub struct Runner {
    binary: PathBuf,
    env: Option<HashMap<String, String>>,
    dir: Option<PathBuf>,
    limits: Limits,
    sem: Arc<Semaphore>,
}

impl Runner {
    /// Creates a new runner with the given binary path, environment, directory, and limits.
    #[must_use]
    pub fn new(
        binary: PathBuf,
        env: Option<HashMap<String, String>>,
        dir: Option<PathBuf>,
        limits: Limits,
    ) -> Self {
        let permits = if limits.concurrent == 0 {
            1
        } else {
            limits.concurrent
        };
        return Self {
            binary,
            env,
            dir,
            limits,
            sem: Arc::new(Semaphore::new(permits)),
        };
    }

    /// Returns the binary path used by this runner.
    #[must_use]
    pub fn binary(&self) -> &Path {
        return &self.binary;
    }

    /// Returns the active limits.
    #[must_use]
    pub const fn limits(&self) -> Limits {
        return self.limits;
    }

    /// Executes a tmux command with the given argument list and optional stdin bytes.
    pub fn execute(&self, args: &[String], input: Option<&[u8]>) -> Result<CommandResult> {
        let _guard = self.sem.acquire();

        if let Some(in_bytes) = input {
            if in_bytes.len() > self.limits.input_bytes {
                return Err(Error::InputLimit);
            }
        }

        let mut cmd = StdCommand::new(&self.binary);
        cmd.args(args);

        if let Some(dir) = &self.dir {
            cmd.current_dir(dir);
        }

        if let Some(env_map) = &self.env {
            cmd.env_clear();
            cmd.envs(env_map);
        }

        if input.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }

        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(Error::Io)?;

        if let Some(in_bytes) = input {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(in_bytes);
                let _ = stdin.flush();
            }
        }

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let max_output = self.limits.output_bytes;

        // Spawn a background thread to read stderr so pipe buffers do not deadlock.
        let stderr_handle = thread::spawn(move || -> Result<Vec<u8>> {
            let mut out = Vec::new();
            if let Some(mut pipe) = stderr_pipe {
                let mut buf = [0u8; 8192];
                loop {
                    let n = pipe.read(&mut buf).map_err(Error::Io)?;
                    if n == 0 {
                        break;
                    }
                    if out.len().saturating_add(n) > max_output {
                        return Err(Error::OutputLimit);
                    }
                    if let Some(chunk) = buf.get(..n) {
                        out.extend_from_slice(chunk);
                    }
                }
            }
            return Ok(out);
        });

        // Read stdout on the current thread with timeout checks.
        let mut stdout = Vec::new();
        let timeout = self.limits.command_timeout;
        let start = Instant::now();

        if let Some(mut pipe) = stdout_pipe {
            let mut buf = [0u8; 8192];
            loop {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Io(IoError::new(
                        IoErrorKind::TimedOut,
                        "tmux command timed out",
                    )));
                }

                let n = pipe.read(&mut buf).map_err(Error::Io)?;
                if n == 0 {
                    break;
                }
                if stdout.len().saturating_add(n) > max_output {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::OutputLimit);
                }
                if let Some(chunk) = buf.get(..n) {
                    stdout.extend_from_slice(chunk);
                }
            }
        }

        let status = wait_with_timeout(&mut child, timeout.saturating_sub(start.elapsed()))?;

        let stderr = match stderr_handle.join() {
            Ok(Ok(data)) => data,
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                return Err(Error::Io(IoError::other("stderr reader thread panicked")));
            }
        };

        return Ok(CommandResult {
            stdout,
            stderr,
            exit_code: status.code(),
        });
    }
}

fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Result<ExitStatus> {
    let start = Instant::now();
    let poll_interval = Duration::from_millis(5);

    loop {
        if let Some(status) = child.try_wait().map_err(Error::Io)? {
            return Ok(status);
        }

        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Io(IoError::new(
                IoErrorKind::TimedOut,
                "tmux command execution timed out",
            )));
        }

        thread::sleep(poll_interval);
    }
}
