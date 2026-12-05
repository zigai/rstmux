//! Subprocess execution runner with concurrency throttling, timeouts, and byte limits.

use std::collections::HashMap;
use std::io::{Error as IoError, ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::process::{Child, Command as StdCommand, Stdio};

use parking_lot::{Condvar, Mutex};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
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

    fn acquire(&self, deadline: Instant) -> Result<SemaphoreGuard<'_>> {
        let mut count = self.permits.lock();

        while *count == 0 {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(timed_out)?;
            if self.cond.wait_for(&mut count, remaining).timed_out() {
                return Err(timed_out());
            }
        }

        if Instant::now() >= deadline {
            return Err(timed_out());
        }
        *count = count.saturating_sub(1);

        return Ok(SemaphoreGuard { sem: self });
    }

    fn release(&self) {
        let mut count = self.permits.lock();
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
pub(crate) struct Runner {
    binary: PathBuf,
    env: Option<HashMap<String, String>>,
    dir: Option<PathBuf>,
    limits: Limits,
    sem: Semaphore,
}

impl Runner {
    /// Creates a new runner with the given binary path, environment, directory, and limits.
    #[must_use]
    pub(crate) fn new(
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
            sem: Semaphore::new(permits),
        };
    }

    pub(crate) fn prepare(&self, args: &[String]) -> StdCommand {
        let mut cmd = StdCommand::new(&self.binary);
        cmd.args(args);

        if let Some(dir) = &self.dir {
            cmd.current_dir(dir);
        }
        if let Some(env) = &self.env {
            cmd.env_clear();
            cmd.envs(env);
        }
        return cmd;
    }

    /// Returns the active limits.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn limits(&self) -> Limits {
        return self.limits;
    }

    /// Executes a tmux command with bounded, concurrent pipe I/O.
    pub(crate) fn execute(&self, args: &[String], input: Option<&[u8]>) -> Result<CommandResult> {
        let deadline = Instant::now()
            .checked_add(self.limits.command_timeout)
            .ok_or_else(timed_out)?;
        return self.execute_until(args, input, deadline);
    }

    pub(crate) fn execute_until(
        &self,
        args: &[String],
        input: Option<&[u8]>,
        deadline: Instant,
    ) -> Result<CommandResult> {
        let _guard = self.sem.acquire(deadline)?;
        let arg_bytes = args
            .iter()
            .map(String::len)
            .fold(0_usize, usize::saturating_add);
        let input_bytes = input.map_or(0, <[u8]>::len);

        if arg_bytes.saturating_add(input_bytes) > self.limits.input_bytes {
            return Err(Error::InputLimit);
        }
        let mut cmd = self.prepare(args);
        cmd.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        let result = self.collect_output(&mut child, input.unwrap_or(&[]), deadline);

        // All pipes are closed before terminating/reaping the child on failure.
        if result.is_err() {
            terminate(&mut child)?;
        }
        return result;
    }

    fn collect_output(
        &self,
        child: &mut Child,
        input: &[u8],
        deadline: Instant,
    ) -> Result<CommandResult> {
        let mut stdin = child.stdin.take();
        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();

        if let Some(pipe) = &stdin {
            set_nonblocking(pipe)?;
        }
        if let Some(pipe) = &stdout_pipe {
            set_nonblocking(pipe)?;
        }
        if let Some(pipe) = &stderr_pipe {
            set_nonblocking(pipe)?;
        }
        let mut written = 0;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();

        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(timed_out)?;
            let mut progress = read_pipe(&mut stdout_pipe, &mut stdout, self.limits.output_bytes)?;
            progress |= read_pipe(&mut stderr_pipe, &mut stderr, self.limits.output_bytes)?;
            progress |= write_pipe(&mut stdin, input, &mut written)?;

            if stdout_pipe.is_none()
                && stderr_pipe.is_none()
                && stdin.is_none()
                && let Some(status) = child.try_wait()?
            {
                return Ok(CommandResult {
                    stdout,
                    stderr,
                    exit_code: status.code(),
                });
            }
            if !progress {
                wait_for_io(
                    &[
                        stdout_pipe
                            .as_ref()
                            .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                        stderr_pipe
                            .as_ref()
                            .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                        stdin
                            .as_ref()
                            .map(|pipe| return (pipe.as_fd(), PollFlags::OUT)),
                    ],
                    remaining,
                )?;
            }
        }
    }
}

/// Blocks until one of `fds` is ready or `timeout` elapses, instead of sleeping in a loop.
///
/// With no descriptors left (all pipes closed while the child has not exited yet), it
/// sleeps briefly so the caller can poll for the exit status.
pub(crate) fn wait_for_io(
    fds: &[Option<(BorrowedFd<'_>, PollFlags)>],
    timeout: Duration,
) -> Result<()> {
    let mut poll_fds: Vec<PollFd<'_>> = fds
        .iter()
        .flatten()
        .map(|&(fd, flags)| return PollFd::from_borrowed_fd(fd, flags))
        .collect();
    if poll_fds.is_empty() {
        thread::sleep(timeout.min(Duration::from_millis(2)));
        return Ok(());
    }
    let timeout = Timespec::try_from(timeout).ok();
    match poll(&mut poll_fds, timeout.as_ref()) {
        Ok(_) | Err(Errno::INTR) => return Ok(()),
        Err(error) => return Err(Error::Io(error.into())),
    }
}

pub(crate) fn timed_out() -> Error {
    return Error::Timeout;
}

pub(crate) fn set_nonblocking(pipe: &impl AsFd) -> Result<()> {
    let flags = fcntl_getfl(pipe).map_err(|error| return Error::Io(error.into()))?;
    return fcntl_setfl(pipe, flags | OFlags::NONBLOCK)
        .map_err(|error| return Error::Io(error.into()));
}

// One bounded read per iteration keeps continuous output from starving cancellation or other pipes.
pub(crate) fn read_pipe(
    pipe: &mut Option<impl Read>,
    output: &mut Vec<u8>,
    limit: usize,
) -> Result<bool> {
    let Some(reader) = pipe else {
        return Ok(false);
    };

    let mut buffer = [0_u8; 8192];

    match reader.read(&mut buffer) {
        Ok(0) => {
            *pipe = None;
            return Ok(true);
        }
        Ok(count) => {
            if output.len().saturating_add(count) > limit {
                return Err(Error::OutputLimit);
            }
            let bytes = buffer.get(..count).ok_or_else(|| {
                return Error::Io(IoError::new(
                    ErrorKind::InvalidData,
                    "reader reported more bytes than buffer capacity",
                ));
            })?;
            output.extend_from_slice(bytes);
            return Ok(true);
        }
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
            return Ok(false);
        }
        Err(error) => return Err(Error::Io(error)),
    }
}

pub(crate) fn write_pipe(
    pipe: &mut Option<impl Write>,
    input: &[u8],
    written: &mut usize,
) -> Result<bool> {
    if *written == input.len() {
        return Ok(pipe.take().is_some());
    }
    let Some(writer) = pipe else {
        return Ok(false);
    };
    let remaining = input.get(*written..).ok_or_else(|| {
        return Error::Io(IoError::new(
            ErrorKind::InvalidInput,
            "written byte count exceeds input length",
        ));
    })?;
    match writer.write(remaining) {
        Ok(0) => {
            return Err(Error::Io(IoError::new(
                ErrorKind::WriteZero,
                "tmux stdin closed",
            )));
        }
        Ok(count) => {
            *written = written.saturating_add(count);
            return Ok(true);
        }
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
            return Ok(false);
        }
        Err(error) => return Err(Error::Io(error)),
    }
}

pub(crate) fn terminate(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_none() {
        child.kill()?;
    }
    child.wait()?;
    return Ok(());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_runner_command_execution_success() {
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
        let res = runner
            .execute(&["-c".to_string(), "echo 'runner ok'".to_string()], None)
            .unwrap();
        assert_eq!(res.exit_code, Some(0));
        assert_eq!(res.stdout_str().unwrap().trim(), "runner ok");
    }

    #[test]
    fn test_runner_binary_input() {
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
        let input_bytes = b"binary\x00data\xff";
        let res = runner
            .execute(&["-c".to_string(), "cat".to_string()], Some(input_bytes))
            .unwrap();
        assert_eq!(res.stdout, input_bytes);
    }

    #[test]
    fn test_runner_drains_output_while_writing_large_input() {
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
        let input = vec![b'x'; 256 * 1024];
        let result = runner
            .execute(
                &["-c".to_string(), "exec tee /dev/stderr".to_string()],
                Some(&input),
            )
            .unwrap();
        assert_eq!(result.exit_code, Some(0));
        assert_eq!(result.stdout, input);
        assert_eq!(result.stderr, input);
    }

    #[test]
    fn test_runner_output_limit() {
        let limits = Limits {
            output_bytes: 4,
            ..Limits::default()
        };
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);
        let res = runner.execute(
            &["-c".to_string(), "echo 'too much output'".to_string()],
            None,
        );
        assert!(matches!(res, Err(Error::OutputLimit)));
    }

    #[test]
    fn test_runner_input_limit() {
        let limits = Limits {
            input_bytes: 4,
            ..Limits::default()
        };
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);
        let res = runner.execute(&["-c".to_string(), "cat".to_string()], Some(b"12345"));
        assert!(matches!(res, Err(Error::InputLimit)));
    }

    #[test]
    fn test_runner_input_limit_counts_arguments() {
        let limits = Limits {
            input_bytes: 16,
            ..Limits::default()
        };
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);
        let res = runner.execute(&["-c".to_string(), "x".repeat(32)], None);
        assert!(matches!(res, Err(Error::InputLimit)));
    }

    #[test]
    fn test_expired_deadline_does_not_start_a_process() {
        let runner = Runner::new(
            PathBuf::from("/nonexistent/rstmux-expired-deadline"),
            None,
            None,
            Limits::default(),
        );
        let result = runner.execute_until(
            &[],
            None,
            Instant::now().checked_sub(Duration::from_secs(1)).unwrap(),
        );
        assert!(matches!(result, Err(Error::Timeout)));
    }

    #[test]
    fn test_runner_timeout() {
        let limits = Limits {
            command_timeout: Duration::from_millis(50),
            ..Limits::default()
        };
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);
        // Silent output and blocked input must both obey the deadline.
        let input = vec![b'x'; 256 * 1024];
        for input in [None, Some(input.as_slice())] {
            let start = Instant::now();
            let res = runner.execute(&["-c".to_string(), "exec sleep 2".to_string()], input);
            assert!(matches!(res, Err(Error::Timeout)));
            assert!(start.elapsed() < Duration::from_secs(1));
        }
    }

    #[test]
    fn test_runner_reports_broken_stdin() {
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
        let input = vec![b'x'; 256 * 1024];
        let result = runner.execute(
            &["-c".to_string(), "exec 0<&-; exec sleep 2".to_string()],
            Some(&input),
        );
        assert!(matches!(result, Err(Error::Io(error)) if error.kind() == ErrorKind::BrokenPipe));
    }

    #[test]
    fn test_runner_timeout_includes_concurrency_wait() {
        let limits = Limits {
            concurrent: 1,
            command_timeout: Duration::from_millis(50),
            ..Limits::default()
        };
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);
        let start = Instant::now();
        let _permit = runner.sem.acquire(start + limits.command_timeout).unwrap();
        let result = runner.execute(&["-c".to_string(), "printf unexpected".to_string()], None);
        assert!(matches!(result, Err(Error::Timeout)));
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn test_runner_stderr_limit_releases_concurrency_permit() {
        let runner = Runner::new(
            PathBuf::from("/bin/sh"),
            None,
            None,
            Limits {
                concurrent: 1,
                output_bytes: 4,
                ..Limits::default()
            },
        );
        let result = runner.execute(
            &[
                "-c".to_string(),
                "printf 'too much' >&2; exec sleep 2".to_string(),
            ],
            None,
        );
        assert!(matches!(result, Err(Error::OutputLimit)));
        let result = runner
            .execute(&["-c".to_string(), "printf ok".to_string()], None)
            .unwrap();
        assert_eq!(result.stdout, b"ok");
    }

    #[test]
    fn test_runner_custom_env_and_dir() {
        let temp_dir = tempfile::tempdir().unwrap();
        let mut env = HashMap::new();
        env.insert("TEST_RUNNER_ENV".to_string(), "my_env_val".to_string());

        let runner = Runner::new(
            PathBuf::from("/bin/sh"),
            Some(env),
            Some(temp_dir.path().to_path_buf()),
            Limits::default(),
        );

        let res = runner
            .execute(
                &["-c".to_string(), "echo \"$TEST_RUNNER_ENV\"".to_string()],
                None,
            )
            .unwrap();
        assert_eq!(res.stdout_str().unwrap().trim(), "my_env_val");
        assert_eq!(runner.limits(), Limits::default());
    }
}
