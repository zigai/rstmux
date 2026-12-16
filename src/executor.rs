//! Subprocess execution runner with concurrency throttling, timeouts, and byte limits.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Error as IoError, ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Child, Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::{Condvar, Mutex};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use rustix::pipe::{PipeFlags, pipe_with};
use std::thread;
use std::time::{Duration, Instant};

use crate::command::CommandResult;
use crate::config::Limits;
use crate::error::{Error, Result};

/// One operation's resources, shared across retries, chunks, and concurrent workers.
///
/// Clones share both charges and cancellation. Input counts encoded bytes, not argv
/// terminators; callers estimating chunk sizes must include those separately.
#[derive(Debug, Clone)]
pub(crate) struct OperationBudget {
    inner: Arc<BudgetInner>,
}

#[derive(Debug)]
struct BudgetInner {
    deadline: Instant,
    remaining: Mutex<RemainingBytes>,
    cancelled: AtomicBool,
    wake_reader: OwnedFd,
    wake_writer: Mutex<Option<OwnedFd>>,
    admissions: Mutex<Vec<Weak<Semaphore>>>,
}

#[derive(Debug)]
struct RemainingBytes {
    input: usize,
    stdout: usize,
    stderr: usize,
}

impl OperationBudget {
    pub(crate) fn new(limits: Limits) -> Result<Self> {
        let deadline = Instant::now()
            .checked_add(limits.command_timeout)
            .ok_or_else(timed_out)?;
        return Self::until(limits, deadline);
    }

    pub(crate) fn new_with_stdout_limit(limits: Limits, stdout_limit: usize) -> Result<Self> {
        let budget = Self::new(limits)?;
        budget.inner.remaining.lock().stdout = stdout_limit;
        return Ok(budget);
    }

    pub(crate) fn until(limits: Limits, deadline: Instant) -> Result<Self> {
        let (wake_reader, wake_writer) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)
            .map_err(|error| return Error::Io(error.into()))?;
        return Ok(Self {
            inner: Arc::new(BudgetInner {
                deadline,
                remaining: Mutex::new(RemainingBytes {
                    input: limits.input_bytes,
                    stdout: limits.output_bytes,
                    stderr: limits.output_bytes,
                }),
                cancelled: AtomicBool::new(false),
                wake_reader,
                wake_writer: Mutex::new(Some(wake_writer)),
                admissions: Mutex::new(Vec::new()),
            }),
        });
    }

    pub(crate) fn deadline(&self) -> Instant {
        return self.inner.deadline;
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        return self.inner.cancelled.load(Ordering::Acquire);
    }

    /// Cancellation is sticky. Never read the wake pipe: EOF wakes every poller.
    pub(crate) fn cancel(&self) {
        if self.inner.cancelled.swap(true, Ordering::AcqRel) {
            return;
        }
        let writer = self.inner.wake_writer.lock().take();
        drop(writer);

        // Do not hold cancellation or byte-counter locks while acquiring a
        // semaphore lock. Its lock pairs notification with the wait transition.
        let admissions = self.inner.admissions.lock().clone();
        for admission in admissions {
            if let Some(semaphore) = admission.upgrade() {
                let _permits = semaphore.permits.lock();
                semaphore.cond.notify_all();
            }
        }
    }

    pub(crate) fn remaining(&self) -> Result<Duration> {
        if self.is_cancelled() {
            return Err(Error::Io(IoError::new(
                ErrorKind::Interrupted,
                "operation canceled",
            )));
        }
        return self
            .deadline()
            .checked_duration_since(Instant::now())
            .filter(|remaining| return !remaining.is_zero())
            .ok_or_else(timed_out);
    }

    pub(crate) fn remaining_input(&self) -> usize {
        return self.inner.remaining.lock().input;
    }

    /// Atomically charges an entire request before admission or dispatch.
    pub(crate) fn charge_input(&self, bytes: usize) -> Result<()> {
        self.remaining()?;
        let mut remaining = self.inner.remaining.lock();
        remaining.input = remaining
            .input
            .checked_sub(bytes)
            .ok_or(Error::InputLimit)?;
        return Ok(());
    }

    /// Charges retained output before the caller allocates or copies it.
    pub(crate) fn charge_stdout(&self, bytes: usize) -> Result<()> {
        self.remaining()?;
        let mut remaining = self.inner.remaining.lock();
        remaining.stdout = remaining
            .stdout
            .checked_sub(bytes)
            .ok_or(Error::OutputLimit)?;
        return Ok(());
    }

    pub(crate) fn charge_stderr(&self, bytes: usize) -> Result<()> {
        self.remaining()?;
        let mut remaining = self.inner.remaining.lock();
        remaining.stderr = remaining
            .stderr
            .checked_sub(bytes)
            .ok_or(Error::OutputLimit)?;
        return Ok(());
    }

    fn retain_output(&self, output: &mut Vec<u8>, bytes: &[u8], stderr: bool) -> Result<()> {
        let retained = {
            let mut remaining = self.inner.remaining.lock();
            let available = if stderr {
                &mut remaining.stderr
            } else {
                &mut remaining.stdout
            };
            let retained = bytes.len().min(*available);
            *available -= retained;
            retained
        };
        if let Some(bytes) = bytes.get(..retained) {
            output.extend_from_slice(bytes);
        }
        if retained != bytes.len() {
            return Err(Error::OutputLimit);
        }
        return Ok(());
    }

    /// Also usable by startup/queue workers; cancellation wakes every waiter.
    pub(crate) fn wait_for_io(&self, fds: &[Option<(BorrowedFd<'_>, PollFlags)>]) -> Result<()> {
        let mut timeout = self.remaining()?;
        let mut poll_fds: Vec<PollFd<'_>> = fds
            .iter()
            .flatten()
            .map(|&(fd, flags)| return PollFd::from_borrowed_fd(fd, flags))
            .collect();
        if poll_fds.is_empty() {
            // No child-status descriptor exists portably.
            timeout = timeout.min(Duration::from_millis(2));
        }
        poll_fds.push(PollFd::from_borrowed_fd(
            self.inner.wake_reader.as_fd(),
            PollFlags::IN,
        ));
        let timeout = Timespec::try_from(timeout).ok();
        match poll(&mut poll_fds, timeout.as_ref()) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(error) => return Err(Error::Io(error.into())),
        }
        self.remaining()?;
        return Ok(());
    }
}

struct AdmissionRegistration<'budget> {
    budget: &'budget OperationBudget,
    semaphore: Weak<Semaphore>,
}

impl Drop for AdmissionRegistration<'_> {
    fn drop(&mut self) {
        let mut admissions = self.budget.inner.admissions.lock();
        if let Some(index) = admissions
            .iter()
            .position(|semaphore| return semaphore.ptr_eq(&self.semaphore))
        {
            admissions.swap_remove(index);
        }
    }
}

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

    #[cfg(test)]
    fn acquire(&self, deadline: Instant) -> Result<SemaphoreGuard<'_>> {
        return self.acquire_inner(deadline, None);
    }

    fn acquire_budget(self: &Arc<Self>, budget: &OperationBudget) -> Result<SemaphoreGuard<'_>> {
        let semaphore = Arc::downgrade(self);
        budget.inner.admissions.lock().push(Weak::clone(&semaphore));
        let _registration = AdmissionRegistration { budget, semaphore };
        return self.acquire_inner(budget.deadline(), Some(budget));
    }

    fn acquire_inner(
        &self,
        deadline: Instant,
        budget: Option<&OperationBudget>,
    ) -> Result<SemaphoreGuard<'_>> {
        let mut count = self.permits.lock();

        while *count == 0 {
            if let Some(budget) = budget {
                budget.remaining()?;
            }
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(timed_out)?;
            if self.cond.wait_for(&mut count, remaining).timed_out() {
                return Err(timed_out());
            }
        }

        if let Some(budget) = budget {
            budget.remaining()?;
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
    env: Option<HashMap<OsString, OsString>>,
    dir: Option<PathBuf>,
    limits: Limits,
    sem: Arc<Semaphore>,
}

impl Runner {
    /// Creates a new runner with the given binary path, environment, directory, and limits.
    #[must_use]
    pub(crate) fn new(
        binary: PathBuf,
        env: Option<HashMap<OsString, OsString>>,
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

    pub(crate) fn prepare(&self, args: &[OsString]) -> StdCommand {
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
    pub(crate) fn execute(&self, args: &[OsString], input: Option<&[u8]>) -> Result<CommandResult> {
        let budget = OperationBudget::new(self.limits)?;
        return self.execute_with_budget(args, input, &budget);
    }

    #[cfg(test)]
    pub(crate) fn execute_until(
        &self,
        args: &[OsString],
        input: Option<&[u8]>,
        deadline: Instant,
    ) -> Result<CommandResult> {
        let budget = OperationBudget::until(self.limits, deadline)?;
        return self.execute_with_budget(args, input, &budget);
    }

    /// Reuses one operation's deadline and cumulative limits across subprocesses.
    pub(crate) fn execute_with_budget(
        &self,
        args: &[OsString],
        input: Option<&[u8]>,
        budget: &OperationBudget,
    ) -> Result<CommandResult> {
        let bytes = args.iter().try_fold(
            self.binary
                .as_os_str()
                .as_bytes()
                .len()
                .checked_add(input.map_or(0, <[u8]>::len))
                .ok_or(Error::InputLimit)?,
            |bytes, arg| {
                return bytes
                    .checked_add(arg.as_bytes().len())
                    .ok_or(Error::InputLimit);
            },
        )?;
        budget.charge_input(bytes)?;
        let _guard = self.sem.acquire_budget(budget)?;
        budget.remaining()?;

        let mut cmd = self.prepare(args);
        cmd.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(Error::Io)?;
        let mut output = CommandResult {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_code: None,
        };
        let result = self.collect_output(&mut child, input.unwrap_or(&[]), budget, &mut output);

        // collect_output owns the pipes, so they close before child cleanup.
        if let Err(primary) = result {
            let source = match terminate(&mut child) {
                Ok(()) => primary,
                Err(cleanup) => Error::Cleanup {
                    primary: Box::new(primary),
                    cleanup: Box::new(cleanup),
                },
            };
            output.exit_code = child
                .try_wait()
                .ok()
                .flatten()
                .and_then(|status| return status.code());
            return Err(Error::Command {
                command: self.binary.display().to_string(),
                result: Box::new(output),
                source: Box::new(source),
            });
        }

        return Ok(output);
    }

    fn collect_output(
        &self,
        child: &mut Child,
        input: &[u8],
        budget: &OperationBudget,
        output: &mut CommandResult,
    ) -> Result<()> {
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
        let CommandResult { stdout, stderr, .. } = output;

        loop {
            budget.remaining()?;
            let mut progress = read_pipe_with_budget(&mut stdout_pipe, stdout, budget, false)?;
            progress |= read_pipe_with_budget(&mut stderr_pipe, stderr, budget, true)?;
            budget.remaining()?;

            progress |= write_pipe(&mut stdin, input, &mut written)?;

            if stdout_pipe.is_none()
                && stderr_pipe.is_none()
                && stdin.is_none()
                && let Some(status) = child.try_wait().map_err(Error::Io)?
            {
                output.exit_code = status.code();
                return Ok(());
            }
            if !progress {
                budget.wait_for_io(&[
                    stdout_pipe
                        .as_ref()
                        .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                    stderr_pipe
                        .as_ref()
                        .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                    stdin
                        .as_ref()
                        .map(|pipe| return (pipe.as_fd(), PollFlags::OUT)),
                ])?;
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

fn read_pipe_with_budget(
    pipe: &mut Option<impl Read>,
    output: &mut Vec<u8>,
    budget: &OperationBudget,
    stderr: bool,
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
            let bytes = buffer.get(..count).ok_or_else(|| {
                return Error::Io(IoError::new(
                    ErrorKind::InvalidData,
                    "reader reported more bytes than buffer capacity",
                ));
            })?;
            budget.retain_output(output, bytes, stderr)?;
            return Ok(true);
        }
        Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
            return Ok(false);
        }
        Err(error) => return Err(Error::Io(error)),
    }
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
    if child.try_wait().map_err(Error::Io)?.is_none() {
        child.kill().map_err(Error::Io)?;
    }
    child.wait().map_err(Error::Io)?;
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
            .execute(&["-c".into(), "echo 'runner ok'".into()], None)
            .unwrap();
        assert_eq!(res.exit_code, Some(0));
        assert_eq!(res.stdout_str().unwrap().trim(), "runner ok");
    }

    #[test]
    fn test_runner_binary_input() {
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
        let input_bytes = b"binary\x00data\xff";
        let res = runner
            .execute(&["-c".into(), "cat".into()], Some(input_bytes))
            .unwrap();
        assert_eq!(res.stdout, input_bytes);
    }

    #[test]
    fn test_runner_drains_output_while_writing_large_input() {
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
        let input = vec![b'x'; 256 * 1024];
        let result = runner
            .execute(&["-c".into(), "exec tee /dev/stderr".into()], Some(&input))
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
        let res = runner.execute(&["-c".into(), "echo 'too much output'".into()], None);
        assert!(matches!(res.unwrap_err().root_cause(), Error::OutputLimit));
    }

    #[test]
    fn test_runner_input_limit() {
        let limits = Limits {
            input_bytes: 4,
            ..Limits::default()
        };
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);
        let res = runner.execute(&["-c".into(), "cat".into()], Some(b"12345"));
        assert!(matches!(res, Err(Error::InputLimit)));
    }

    #[test]
    fn test_runner_input_limit_counts_arguments() {
        let limits = Limits {
            input_bytes: 16,
            ..Limits::default()
        };
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);
        let res = runner.execute(&["-c".into(), "x".repeat(32).into()], None);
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
            let res = runner.execute(&["-c".into(), "exec sleep 2".into()], input);
            assert!(matches!(res.unwrap_err().root_cause(), Error::Timeout));
            assert!(start.elapsed() < Duration::from_secs(1));
        }
    }

    #[test]
    fn test_runner_reports_broken_stdin() {
        let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
        let input = vec![b'x'; 256 * 1024];
        let result = runner.execute(
            &["-c".into(), "exec 0<&-; exec sleep 2".into()],
            Some(&input),
        );
        assert!(
            matches!(result.unwrap_err().root_cause(), Error::Io(error) if error.kind() == ErrorKind::BrokenPipe)
        );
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
        let result = runner.execute(&["-c".into(), "printf unexpected".into()], None);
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
            &["-c".into(), "printf 'too much' >&2; exec sleep 2".into()],
            None,
        );
        assert!(matches!(
            result.unwrap_err().root_cause(),
            Error::OutputLimit
        ));
        let result = runner
            .execute(&["-c".into(), "printf ok".into()], None)
            .unwrap();
        assert_eq!(result.stdout, b"ok");
    }

    #[test]
    fn test_runner_custom_env_and_dir() {
        let temp_dir = tempfile::tempdir().unwrap();
        let mut env = HashMap::new();
        env.insert("TEST_RUNNER_ENV".into(), "my_env_val".into());

        let runner = Runner::new(
            PathBuf::from("/bin/sh"),
            Some(env),
            Some(temp_dir.path().to_path_buf()),
            Limits::default(),
        );

        let res = runner
            .execute(&["-c".into(), "echo \"$TEST_RUNNER_ENV\"".into()], None)
            .unwrap();
        assert_eq!(res.stdout_str().unwrap().trim(), "my_env_val");
        assert_eq!(runner.limits(), Limits::default());
    }
}
