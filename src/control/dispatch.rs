//! Bounded, synchronous control-mode dispatch and worker ownership.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{Error as IoError, ErrorKind, Read, Result as IoResult, Write};
use std::mem;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use std::str;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{RecvTimeoutError, Sender, bounded, unbounded};
use parking_lot::{Condvar, Mutex, MutexGuard};
use rustix::event::PollFlags;
use rustix::io::{self as unix_io, Errno};
use rustix::pipe::{PipeFlags, pipe_with};

use crate::command::{Command, CommandResult, CommandSequence};
use crate::config::Limits;
use crate::control::codec::{ControlFrame, parse_control_line};
use crate::control::events::Event;
use crate::control::stream::{EventOptions, EventStream, EventSubscriber};
use crate::error::{
    ControlFailure, ControlFailureKind, CreatedObject, Effect, Error, ObjectKind, Outcome, Result,
};
use crate::executor::{OperationBudget, read_pipe, set_nonblocking, terminate, wait_for_io};
use crate::handles::{PaneId, SessionId};
use crate::wire::records::{RECORD_PREFIX, RecordScan, read_record_bytes_fields, scan_record};

const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
const CANCEL_POLL: Duration = Duration::from_millis(20);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Queued,
    Writing,
    Sent,
}

#[derive(Debug)]
struct Request {
    id: u64,
    nonce: Vec<u8>,
    marker_seen: bool,
    wire: Option<Vec<u8>>,
    reserved: usize,
    phase: Phase,
    written: usize,
    drain_deadline: Option<Instant>,
    budget: OperationBudget,
    response_sender: Sender<Result<CommandResult>>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    failed: bool,
    overflow: bool,
}

#[derive(Debug)]
struct Admission {
    pending: VecDeque<Request>,
    bytes: usize,
    depth: usize,
    max_bytes: usize,
}

#[derive(Debug)]
struct EventQuota {
    streams: usize,
    bytes: usize,
    max_streams: usize,
    max_bytes: usize,
}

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupPhase {
    AwaitingMarker,
    AwaitingAcknowledgment,
    Complete,
}

struct SessionExit {
    reason: Option<String>,
}

#[derive(Debug)]
struct Startup {
    marker: Option<Vec<u8>>,
    phase: StartupPhase,
    output: Vec<u8>,
    failure: Option<Arc<ControlFailure>>,
    creating_session: bool,
    confirms_creation: bool,
    created_session: Option<SessionId>,
}

#[derive(Debug)]
pub(crate) struct Dispatcher {
    state: Arc<State>,
}

#[derive(Debug)]
struct State {
    admission: Mutex<Admission>,
    admission_changed: Condvar,
    subscribers: Mutex<Vec<EventSubscriber>>,
    event_quota: Arc<Mutex<EventQuota>>,
    output: Mutex<OutputPolicy>,
    output_change: Mutex<()>,
    wake: Mutex<Option<OwnedFd>>,
    closed: AtomicBool,
    explicit_close: AtomicBool,
    child_pid: u32,
    generation: u64,
    prefix: String,
    next_nonce: AtomicU64,
    startup: Mutex<Startup>,
    startup_changed: Condvar,
    terminal: Mutex<Option<Arc<ControlFailure>>>,
    terminal_changed: Condvar,
    completion: Mutex<bool>,
    completed: Condvar,
    diagnostics: Mutex<Vec<u8>>,
    limits: Limits,
    frame_bytes: usize,
}

enum Reap {
    Register(u64, JoinHandle<()>, Arc<State>),
    Ready(u64),
}

static REAPER: LazyLock<Sender<Reap>> = LazyLock::new(|| {
    let (sender, receiver) = unbounded();
    // The only process-lifetime thread. It never waits for a live worker:
    // Ready is emitted after the worker's owned pipes and child are gone.
    thread::spawn(move || {
        let mut workers = HashMap::new();
        let mut ready = HashSet::new();
        while let Ok(message) = receiver.recv() {
            let id = match message {
                Reap::Register(id, handle, state) => {
                    workers.insert(id, (handle, state));
                    id
                }
                Reap::Ready(id) => {
                    ready.insert(id);
                    id
                }
            };
            if ready.contains(&id)
                && let Some((handle, state)) = workers.remove(&id)
            {
                ready.remove(&id);
                if handle.join().is_err() {
                    let cause = state.set_terminal(ControlFailureKind::WorkerPanicked, None);
                    state.request_close();
                    state.startup.lock().failure = Some(Arc::clone(&cause));
                    state.startup_changed.notify_all();
                    state.fail_pending(&cause);
                    state.subscribers.lock().clear();
                }

                *state.completion.lock() = true;
                state.completed.notify_all();
            }
        }
    });
    return sender;
});

fn reaper() -> &'static Sender<Reap> {
    return &REAPER;
}

struct ReadyToJoin(u64);

impl Drop for ReadyToJoin {
    fn drop(&mut self) {
        drop(reaper().send(Reap::Ready(self.0)));
    }
}

// std::process::Child does not reap on drop. This guard also covers unwinding.
struct OwnedChild(Child);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        drop(terminate(&mut self.0));
    }
}

enum Input {
    Pipe(ChildStdin),
    Pty(File),
}

impl AsFd for Input {
    fn as_fd(&self) -> BorrowedFd<'_> {
        return match self {
            Self::Pipe(pipe) => pipe.as_fd(),
            Self::Pty(file) => file.as_fd(),
        };
    }
}

impl Write for Input {
    fn write(&mut self, buf: &[u8]) -> IoResult<usize> {
        return match self {
            Self::Pipe(pipe) => pipe.write(buf),
            Self::Pty(file) => file.write(buf),
        };
    }

    fn flush(&mut self) -> IoResult<()> {
        return Ok(());
    }
}

enum Output {
    Pipe(ChildStdout),
    Pty(File),
}

impl AsFd for Output {
    fn as_fd(&self) -> BorrowedFd<'_> {
        return match self {
            Self::Pipe(pipe) => pipe.as_fd(),
            Self::Pty(file) => file.as_fd(),
        };
    }
}

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
        return match self {
            Self::Pipe(pipe) => pipe.read(buf),
            Self::Pty(file) => match file.read(buf) {
                // A PTY reports EIO only after its already-buffered data drains.
                Err(error) if error.raw_os_error() == Some(Errno::IO.raw_os_error()) => Ok(0),
                result => result,
            },
        };
    }
}

fn random_prefix() -> Result<String> {
    let mut random = [0_u8; 16];
    getrandom::fill(&mut random).map_err(|error| {
        return Error::Io(IoError::other(error));
    })?;
    let mut prefix = String::with_capacity(32);
    use std::fmt::Write as _;
    for byte in random {
        write!(prefix, "{byte:02x}").map_err(|source| {
            return Error::Io(IoError::other(source));
        })?;
    }

    return Ok(prefix);
}

fn completion_command(marker: &str, pid: u32) -> Result<Command> {
    return Command::with_args(
        "list-clients",
        &[
            "-F",
            marker,
            "-f",
            &format!("#{{==:#{{client_pid}},{pid}}}"),
        ],
    );
}

fn acknowledgment_command(marker: &str) -> Result<Command> {
    return Command::with_args("list-clients", &["-F", &format!("{marker}-ACK")]);
}

impl Dispatcher {
    // Legacy startup is only a scripted-worker test seam. Real connections always
    // provide the independent identity/client bootstrap to spawn_with.
    #[cfg(test)]
    pub(crate) fn spawn(child: Child, limits: Limits, no_output: bool) -> Result<Arc<Self>> {
        let budget = OperationBudget::new(limits)?;
        return Self::spawn_inner(
            child,
            limits,
            no_output,
            64,
            8 << 20,
            4 << 20,
            false,
            false,
            None,
            None,
            None,
            &budget,
        );
    }

    pub(crate) fn spawn_with(
        child: Child,
        limits: Limits,
        no_output: bool,
        queue_depth: usize,
        queued_bytes: usize,
        frame_bytes: usize,
        creating_session: bool,
        confirms_creation: bool,
        bootstrap: Command,
        pty: Option<(File, File)>,
        observer: Option<&dyn Fn(Arc<Self>)>,
        budget: &OperationBudget,
    ) -> Result<Arc<Self>> {
        return Self::spawn_inner(
            child,
            limits,
            no_output,
            queue_depth,
            queued_bytes,
            frame_bytes,
            creating_session,
            confirms_creation,
            Some(bootstrap),
            pty,
            observer,
            budget,
        );
    }

    fn spawn_inner(
        child: Child,
        limits: Limits,
        no_output: bool,
        queue_depth: usize,
        queued_bytes: usize,
        frame_bytes: usize,
        creating_session: bool,
        confirms_creation: bool,
        bootstrap: Option<Command>,
        pty: Option<(File, File)>,
        observer: Option<&dyn Fn(Arc<Self>)>,
        budget: &OperationBudget,
    ) -> Result<Arc<Self>> {
        let mut child = OwnedChild(child);
        let prefix = random_prefix()?;
        let startup_marker = if bootstrap.is_some() {
            Some(format!("TRST-STARTUP-{}", random_prefix()?))
        } else {
            None
        };
        let (input, output, is_pty) = match pty {
            Some((reader, writer)) => (Input::Pty(writer), Output::Pty(reader), true),
            None => (
                Input::Pipe(child.0.stdin.take().ok_or_else(|| {
                    return Error::Protocol("missing control stdin".into());
                })?),
                Output::Pipe(child.0.stdout.take().ok_or_else(|| {
                    return Error::Protocol("missing control stdout".into());
                })?),
                false,
            ),
        };
        let stderr = child
            .0
            .stderr
            .take()
            .ok_or_else(|| return Error::Protocol("missing control stderr".into()))?;
        set_nonblocking(&input)?;
        set_nonblocking(&output)?;
        set_nonblocking(&stderr)?;

        let (wake_reader, wake_writer) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)
            .map_err(|error| return Error::Io(error.into()))?;
        let state = Arc::new(State {
            admission: Mutex::new(Admission {
                pending: VecDeque::new(),
                bytes: 0,
                depth: if queue_depth == 0 { 64 } else { queue_depth },
                max_bytes: if queued_bytes == 0 {
                    8 << 20
                } else {
                    queued_bytes
                },
            }),
            admission_changed: Condvar::new(),
            subscribers: Mutex::new(Vec::new()),
            event_quota: Arc::new(Mutex::new(EventQuota {
                streams: 0,
                bytes: 0,
                max_streams: 8,
                max_bytes: 32 << 20,
            })),
            output: Mutex::new(OutputPolicy {
                native_off: no_output,
                selective: no_output,
                panes: HashMap::new(),
            }),
            output_change: Mutex::new(()),
            wake: Mutex::new(Some(wake_writer)),
            closed: AtomicBool::new(false),
            explicit_close: AtomicBool::new(false),
            child_pid: child.0.id(),
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            prefix,
            next_nonce: AtomicU64::new(0),
            startup: Mutex::new(Startup {
                marker: startup_marker
                    .as_ref()
                    .map(|marker| return marker.as_bytes().to_vec()),
                phase: StartupPhase::AwaitingMarker,
                output: Vec::new(),
                failure: None,
                creating_session,
                confirms_creation,
                created_session: None,
            }),
            startup_changed: Condvar::new(),
            terminal: Mutex::new(None),
            terminal_changed: Condvar::new(),
            completion: Mutex::new(false),
            completed: Condvar::new(),
            diagnostics: Mutex::new(Vec::new()),
            limits,
            frame_bytes: if frame_bytes == 0 {
                4 << 20
            } else {
                frame_bytes
            },
        });
        let initial_wire = if let Some(mut bootstrap) = bootstrap {
            bootstrap
                .arg("-f")?
                .arg(format!("#{{==:#{{client_pid}},{}}}", state.child_pid))?;
            let mut wire = bootstrap.to_control_line()?.into_bytes();
            wire.push(b'\n');
            let marker = startup_marker
                .as_deref()
                .ok_or_else(|| return Error::Protocol("missing startup marker".into()))?;
            wire.extend_from_slice(
                completion_command(marker, state.child_pid)?
                    .to_control_line()?
                    .as_bytes(),
            );
            wire.push(b'\n');
            wire.extend_from_slice(
                acknowledgment_command(marker)?
                    .to_control_line()?
                    .as_bytes(),
            );
            wire.push(b'\n');
            budget.charge_input(wire.len())?;

            wire
        } else {
            Vec::new()
        };
        let worker_state = Arc::clone(&state);
        let id = state.generation;
        // Register may race Ready; the reaper explicitly retains either ordering.
        let worker = thread::spawn(move || {
            let _ready = ReadyToJoin(id);

            worker_state.run_reader_loop(
                input,
                output,
                stderr,
                wake_reader,
                child,
                initial_wire,
                is_pty,
            );
        });
        drop(reaper().send(Reap::Register(id, worker, Arc::clone(&state))));
        let dispatcher = Arc::new(Self { state });

        if let Some(observer) = observer {
            observer(Arc::clone(&dispatcher));
        }

        let startup = (|| {
            let mut startup = dispatcher.state.startup.lock();

            loop {
                if let Some(cause) = &startup.failure {
                    return Err(Error::ControlTerminated {
                        cause: Arc::clone(cause),
                    });
                }
                if startup.phase == StartupPhase::Complete {
                    return Ok(());
                }
                let remaining = budget.remaining()?;
                dispatcher
                    .state
                    .startup_changed
                    .wait_for(&mut startup, remaining.min(CANCEL_POLL));
            }
        })();
        if let Err(primary) = startup {
            let primary = if dispatcher.created_session().is_some() {
                primary.into_operation("control startup", dispatcher.startup_outcome())
            } else {
                primary
            };
            return match dispatcher.close() {
                Ok(()) => Err(primary),
                Err(cleanup) if matches!(cleanup.root_cause(), Error::ShutdownIncomplete) => {
                    Err(Error::Cleanup {
                        primary: Box::new(primary),
                        cleanup: Box::new(cleanup),
                    })
                }
                Err(_) => Err(primary),
            };
        }
        return Ok(dispatcher);
    }

    pub(crate) fn child_pid(&self) -> u32 {
        return self.state.child_pid;
    }

    pub(crate) fn generation(&self) -> u64 {
        return self.state.generation;
    }

    pub(crate) fn is_closed(&self) -> bool {
        return self.state.is_closed();
    }

    pub(crate) fn ensure_live(&self) -> Result<()> {
        if self.is_closed() {
            return Err(self.state.terminal_error());
        }
        return Ok(());
    }

    pub(crate) fn bootstrap_output(&self) -> Vec<u8> {
        return self.state.startup.lock().output.clone();
    }

    pub(crate) fn created_session(&self) -> Option<SessionId> {
        return self.state.startup.lock().created_session.clone();
    }

    pub(crate) fn startup_outcome(&self) -> Outcome {
        let startup = self.state.startup.lock();
        return startup
            .created_session
            .as_ref()
            .filter(|_| return startup.confirms_creation)
            .map_or_else(
                || return Outcome::new(Effect::Unknown),
                |session| {
                    return Outcome::new(Effect::Confirmed).with_created(vec![CreatedObject {
                        kind: ObjectKind::Session,
                        raw_id: session.as_str().to_string(),
                    }]);
                },
            );
    }

    pub(crate) fn stderr(&self) -> Vec<u8> {
        return self.state.diagnostics.lock().clone();
    }

    pub(crate) fn configure_events(&self, event_bytes: usize, max_streams: usize) {
        let mut quota = self.state.event_quota.lock();
        quota.max_bytes = if event_bytes == 0 {
            32 << 20
        } else {
            event_bytes
        };
        quota.max_streams = if max_streams == 0 { 8 } else { max_streams };
    }

    pub(crate) fn subscribe(&self, opts: &EventOptions) -> Result<EventStream> {
        let (_, bytes) = opts.validated_limits()?;

        self.ensure_live()?;
        let mut quota = self.state.event_quota.lock();

        if quota.streams >= quota.max_streams || bytes > quota.max_bytes.saturating_sub(quota.bytes)
        {
            return Err(Error::ResourceLimit("control event streams".into()));
        }
        quota.streams += 1;
        quota.bytes += bytes;
        drop(quota);

        let weak = Arc::downgrade(&self.state.event_quota);
        let (subscriber, stream) = EventSubscriber::new(opts, move || {
            if let Some(quota) = weak.upgrade() {
                let mut quota = quota.lock();
                quota.streams -= 1;
                quota.bytes -= bytes;
            }
        })?;
        let mut subscribers = self.state.subscribers.lock();
        self.ensure_live()?;

        subscribers.push(subscriber);

        return Ok(stream);
    }

    pub(crate) fn output_change(&self) -> MutexGuard<'_, ()> {
        return self.state.output_change.lock();
    }

    pub(crate) fn snapshot_output_policy(&self) -> (bool, bool, HashMap<PaneId, bool>) {
        let output = self.state.output.lock();
        return (output.native_off, output.selective, output.panes.clone());
    }

    pub(crate) fn set_output_policy(
        &self,
        panes: &[(PaneId, bool)],
        selective: bool,
        native_off: bool,
    ) {
        let mut output = self.state.output.lock();
        output.native_off = native_off;
        output.selective = selective;
        output.panes.clear();
        output.panes.extend(panes.iter().cloned());
    }

    pub(crate) fn send_command(&self, command: &Command) -> Result<CommandResult> {
        let budget = OperationBudget::new(self.state.limits)?;
        return self.execute(&CommandSequence::new(vec![command.clone()]), &budget);
    }

    pub(crate) fn execute(
        &self,
        sequence: &CommandSequence,
        budget: &OperationBudget,
    ) -> Result<CommandResult> {
        return self.state.execute(sequence, budget);
    }

    pub(crate) fn close(&self) -> Result<()> {
        self.state.explicit_close.store(true, Ordering::Release);
        self.state.request_close();
        return self.wait_until(Some(Instant::now() + DRAIN_TIMEOUT));
    }

    pub(crate) fn close_with_budget(&self, budget: &OperationBudget) -> Result<()> {
        self.state.explicit_close.store(true, Ordering::Release);
        self.state.request_close();
        let mut completed = self.state.completion.lock();
        while !*completed {
            let remaining = budget.remaining()?;
            self.state
                .completed
                .wait_for(&mut completed, remaining.min(CANCEL_POLL));
        }
        drop(completed);

        return self.wait_until(None);
    }

    pub(crate) fn cleanup_complete(&self) -> bool {
        return *self.state.completion.lock();
    }

    pub(crate) fn wait(&self) -> Result<()> {
        return self.wait_until(None);
    }

    fn wait_until(&self, deadline: Option<Instant>) -> Result<()> {
        let mut completed = self.state.completion.lock();
        while !*completed {
            if let Some(deadline) = deadline {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err(Error::ShutdownIncomplete);
                };
                self.state.completed.wait_for(&mut completed, remaining);
            } else {
                self.state.completed.wait(&mut completed);
            }
        }

        if let Some(cause) = &*self.state.terminal.lock()
            && *cause.kind() != ControlFailureKind::Closed
        {
            return Err(Error::ControlTerminated {
                cause: Arc::clone(cause),
            });
        }
        return Ok(());
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        self.state.explicit_close.store(true, Ordering::Release);
        self.state.request_close();
    }
}

fn dispatch_error(source: Error, dispatched: bool) -> Error {
    return Error::Operation {
        operation: "control command".into(),
        outcome: Outcome::new(if dispatched {
            Effect::Unknown
        } else {
            Effect::NotSent
        }),
        source: Box::new(source),
    };
}

impl State {
    fn is_closed(&self) -> bool {
        return self.closed.load(Ordering::Acquire);
    }

    fn request_close(&self) {
        self.closed.store(true, Ordering::Release);
        drop(self.wake.lock().take());
        self.admission_changed.notify_all();
        self.startup_changed.notify_all();
    }

    fn terminal_error(&self) -> Error {
        let mut terminal = self.terminal.lock();
        loop {
            if let Some(cause) = terminal.as_ref() {
                return Error::ControlTerminated {
                    cause: Arc::clone(cause),
                };
            }
            self.terminal_changed.wait(&mut terminal);
        }
    }

    fn set_terminal(&self, kind: ControlFailureKind, source: Option<Error>) -> Arc<ControlFailure> {
        let mut terminal = self.terminal.lock();
        let cause = Arc::clone(terminal.get_or_insert_with(|| {
            return Arc::new(ControlFailure::new(
                kind,
                source,
                self.diagnostics.lock().clone(),
            ));
        }));
        self.terminal_changed.notify_all();
        return cause;
    }

    fn execute(
        &self,
        sequence: &CommandSequence,
        budget: &OperationBudget,
    ) -> Result<CommandResult> {
        let id = self.next_nonce.fetch_add(1, Ordering::Relaxed);
        let marker = format!("TRST-COMPLETE-{}-{id}", self.prefix);
        let mut wire = sequence.to_command_text()?.into_bytes();
        wire.extend_from_slice(b"\n");
        wire.extend_from_slice(
            completion_command(&marker, self.child_pid)?
                .to_control_line()?
                .as_bytes(),
        );
        wire.push(b'\n');
        wire.extend_from_slice(
            acknowledgment_command(&marker)?
                .to_control_line()?
                .as_bytes(),
        );
        wire.push(b'\n');
        let reserved = wire.len();
        budget.charge_input(reserved)?;

        let (sender, receiver) = bounded(1);
        {
            let mut admission = self.admission.lock();

            if reserved > admission.max_bytes {
                return Err(Error::ResourceLimit("control request wire bytes".into()));
            }
            loop {
                if self.is_closed() {
                    return Err(dispatch_error(self.terminal_error(), false));
                }
                let remaining = budget
                    .remaining()
                    .map_err(|error| return dispatch_error(error, false))?;
                if admission.pending.len() < admission.depth
                    && reserved <= admission.max_bytes - admission.bytes
                {
                    break;
                }
                self.admission_changed
                    .wait_for(&mut admission, remaining.min(CANCEL_POLL));
            }

            admission.bytes += reserved;
            admission.pending.push_back(Request {
                id,
                nonce: marker.into_bytes(),
                marker_seen: false,
                wire: Some(wire),
                reserved,
                phase: Phase::Queued,
                written: 0,
                drain_deadline: None,
                budget: budget.clone(),
                response_sender: sender,
                stdout: Vec::new(),
                stderr: Vec::new(),
                failed: false,
                overflow: false,
            });
        }

        self.wake_worker();

        loop {
            let remaining = match budget.remaining() {
                Ok(remaining) => remaining,
                Err(error) => return Err(self.cancel_request(id, error)),
            };
            match receiver.recv_timeout(remaining.min(CANCEL_POLL)) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(dispatch_error(self.terminal_error(), true));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn wake_worker(&self) {
        if let Some(writer) = self.wake.lock().as_ref() {
            // A full wake pipe is already readable; a closed one means shutdown
            // has already woken the worker. No request result depends on this hint.
            while let Err(Errno::INTR) = unix_io::write(writer, b"x") {}
        }
    }

    fn cancel_request(&self, id: u64, source: Error) -> Error {
        let mut admission = self.admission.lock();
        let Some((index, request)) = admission
            .pending
            .iter_mut()
            .enumerate()
            .find(|(_, request)| return request.id == id)
        else {
            return dispatch_error(source, true);
        };
        let dispatched = request.written != 0;

        if dispatched {
            request.stdout.clear();
            request.stderr.clear();
            request.drain_deadline = Some(Instant::now() + DRAIN_TIMEOUT);
        } else if let Some(request) = admission.pending.remove(index) {
            admission.bytes -= request.reserved;

            self.admission_changed.notify_all();
        }
        drop(admission);

        self.wake_worker();

        return dispatch_error(source, dispatched);
    }

    fn broadcast_event(&self, event: &Event) {
        if let Event::Output { pane_id, .. } | Event::ExtendedOutput { pane_id, .. } = event
            && !self.output.lock().allows(pane_id)
        {
            return;
        }
        self.subscribers
            .lock()
            .retain(|subscriber| return subscriber.deliver(event));
    }

    fn fail_pending(&self, cause: &Arc<ControlFailure>) {
        let requests = {
            let mut admission = self.admission.lock();
            admission.bytes = 0;
            mem::take(&mut admission.pending)
        };
        self.admission_changed.notify_all();

        for request in requests {
            let error = dispatch_error(
                Error::ControlTerminated {
                    cause: Arc::clone(cause),
                },
                request.written != 0,
            );
            let result = CommandResult {
                stdout: request.stdout,
                stderr: request.stderr,
                exit_code: None,
            };
            drop(request.response_sender.send(Err(Error::Command {
                command: "control command".into(),
                result: Box::new(result),
                source: Box::new(error),
            })));
        }
    }

    fn run_reader_loop(
        &self,
        mut input: Input,
        output: Output,
        stderr: ChildStderr,
        wake: OwnedFd,
        mut child: OwnedChild,
        initial_wire: Vec<u8>,
        pty: bool,
    ) {
        let mut session_exit = None;
        // Keep every pipe alive through status sampling and reaping. In
        // particular, closing stdin makes tmux exit with its sticky command
        // status (1 after any rejected command). Sampling after that close
        // races our own shutdown against a genuine spontaneous client exit.
        let mut output = Some(output);
        let mut stderr = Some(stderr);
        let result = self.read_frames(
            &mut input,
            &mut output,
            &mut stderr,
            &wake,
            initial_wire,
            pty,
            &mut session_exit,
        );
        self.request_close();
        // Drain buffered frames before consulting process status. A specific parser
        // failure wins over an incidental subsequent client exit.
        let explicit = self.explicit_close.load(Ordering::Acquire);
        let mut status = child.0.try_wait();

        if result.is_ok() && !explicit {
            let deadline = Instant::now() + DRAIN_TIMEOUT;
            while matches!(status, Ok(None))
                && Instant::now() < deadline
                && !self.explicit_close.load(Ordering::Acquire)
            {
                // There is no portable child-status descriptor. This short
                // bounded wait allows a naturally exiting client to be reaped
                // without ever attributing our own forced kill to tmux.
                // This wait is only a delay before the next status sample.
                drop(wait_for_io(&[], Duration::from_millis(2)));

                status = child.0.try_wait();
            }
        }

        let explicit = self.explicit_close.load(Ordering::Acquire);
        let (kind, source) = match result {
            Err(error) => {
                let kind = match error.root_cause() {
                    Error::Protocol(_) | Error::Record(_) => ControlFailureKind::Protocol,
                    Error::OutputLimit => ControlFailureKind::OutputLimit,
                    _ => ControlFailureKind::Io,
                };
                (kind, Some(error))
            }
            Ok(()) => match status {
                Ok(Some(status)) if !status.success() => (
                    ControlFailureKind::ProcessExited {
                        code: status.code(),
                        signal: status.signal(),
                    },
                    None,
                ),
                Err(error) => (ControlFailureKind::Io, Some(Error::Io(error))),
                _ if explicit => (ControlFailureKind::Closed, None),
                _ if session_exit.is_some() => (
                    ControlFailureKind::SessionExited {
                        reason: session_exit.and_then(|exit| return exit.reason),
                    },
                    None,
                ),
                Ok(Some(status)) => (
                    ControlFailureKind::ProcessExited {
                        code: status.code(),
                        signal: status.signal(),
                    },
                    None,
                ),
                _ => (
                    ControlFailureKind::Io,
                    Some(Error::Io(IoError::new(
                        ErrorKind::UnexpectedEof,
                        "control client closed stdout",
                    ))),
                ),
            },
        };
        // Own and reap the child before terminal completion can be published.
        let cleanup = terminate(&mut child.0);
        let (kind, source) = match (source, cleanup) {
            (Some(primary), Err(cleanup)) => (
                kind,
                Some(Error::Cleanup {
                    primary: Box::new(primary),
                    cleanup: Box::new(cleanup),
                }),
            ),
            (None, Err(error)) => (ControlFailureKind::Io, Some(error)),
            (source, Ok(())) => (kind, source),
        };

        drop(input);
        drop(output);
        drop(stderr);

        let cause = self.set_terminal(kind, source);
        {
            let mut startup = self.startup.lock();
            if startup.phase != StartupPhase::Complete {
                startup.failure = Some(Arc::clone(&cause));
            }
        }
        self.startup_changed.notify_all();
        self.fail_pending(&cause);
        // Dropping subscriber producers preserves queued events for consumers.
        self.subscribers.lock().clear();
    }

    fn finish_block(&self, block: Block, failed: bool) -> Result<()> {
        {
            let mut startup = self.startup.lock();
            if startup.phase != StartupPhase::Complete {
                if block
                    .data
                    .windows(b"TRST-STARTUP-UNSUPPORTED".len())
                    .any(|part| return part == b"TRST-STARTUP-UNSUPPORTED")
                {
                    return Err(Error::Unsupported("control daemon version".into()));
                }
                if failed {
                    let result = CommandResult {
                        stdout: Vec::new(),
                        stderr: block.data,
                        exit_code: Some(1),
                    };
                    return result.check_success("open control");
                }
                if startup.marker.is_none() {
                    startup.phase = StartupPhase::Complete;

                    self.startup_changed.notify_all();
                } else if let Some(marker) = &startup.marker {
                    if exact_marker(&block.data, marker) {
                        startup.phase = StartupPhase::AwaitingAcknowledgment;
                    } else if acknowledgment(&block.data, marker) {
                        if startup.phase != StartupPhase::AwaitingAcknowledgment {
                            return Err(Error::Protocol(
                                "startup completion client disappeared".into(),
                            ));
                        }
                        startup.phase = StartupPhase::Complete;

                        self.startup_changed.notify_all();
                    } else {
                        if startup.creating_session && startup.created_session.is_none() {
                            let mut input = block.data.as_slice();

                            if let Ok(row) = read_record_bytes_fields(&mut input, self.frame_bytes)
                                && let [session] = row.as_slice()
                                && input.is_empty()
                            {
                                let id = str::from_utf8(session).map_err(|source| {
                                    return Error::protocol_source(
                                        "invalid startup session id",
                                        source,
                                    );
                                })?;
                                startup.created_session = Some(SessionId::new(id)?);
                                return Ok(());
                            }
                        }

                        if startup.output.len().saturating_add(block.data.len()) > self.frame_bytes
                        {
                            return Err(Error::OutputLimit);
                        }
                        startup.output.extend_from_slice(&block.data);
                    }
                }
                return Ok(());
            }
        }

        if block.id.flags == 0 {
            return Ok(());
        }
        let mut admission = self.admission.lock();
        let Some(request) = admission.pending.front_mut() else {
            return Ok(());
        };
        if request.phase == Phase::Queued {
            return Err(Error::Protocol("response before request dispatch".into()));
        }
        if exact_marker(&block.data, &request.nonce) {
            if failed {
                return Err(Error::Protocol(
                    "control completion command rejected".into(),
                ));
            }
            request.marker_seen = true;
            return Ok(());
        }
        if acknowledgment(&block.data, &request.nonce) {
            if failed || !request.marker_seen {
                return Err(Error::Protocol(
                    "control completion client disappeared".into(),
                ));
            }
            if let Some(request) = admission.pending.pop_front() {
                admission.bytes -= request.reserved;

                self.admission_changed.notify_all();

                drop(admission);

                if request.drain_deadline.is_none() {
                    let sender = request.response_sender.clone();
                    drop(sender.send(complete(request)));
                }
            }
            return Ok(());
        }

        // The following acknowledgement distinguishes an empty or rejected
        // PID-filtered completion block from ordinary command output.
        request.failed |= failed;

        if request.drain_deadline.is_some() {
            return Ok(());
        }
        let charge = if failed {
            request.budget.charge_stderr(block.data.len())
        } else {
            request.budget.charge_stdout(block.data.len())
        };
        if charge.is_err()
            || request
                .stdout
                .len()
                .saturating_add(request.stderr.len())
                .saturating_add(block.data.len())
                > self.limits.output_bytes
        {
            request.overflow = true;
        } else if failed {
            request.stderr.extend_from_slice(&block.data);
        } else {
            request.stdout.extend_from_slice(&block.data);
        }
        return Ok(());
    }

    fn handle_line(
        &self,
        line: &[u8],
        block: &mut Option<Block>,
        session_exit: &mut Option<SessionExit>,
    ) -> Result<()> {
        let now = SystemTime::now();
        // CR stripping applies only to framing, never ordinary payload text.
        let framing = line.strip_suffix(b"\r").unwrap_or(line);
        let parsed = parse_control_line(framing, now);
        if let Some(current) = block {
            match parsed {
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
                ) => {
                    if current.id
                        != (BlockId {
                            timestamp,
                            number,
                            flags,
                        })
                    {
                        return Err(Error::Protocol("mismatched control frame IDs".into()));
                    }
                    if let Some(finished) = block.take() {
                        return self.finish_block(finished, framing.starts_with(b"%error "));
                    }
                }
                Ok(ControlFrame::Begin { .. }) => {
                    return Err(Error::Protocol("nested control frame begin".into()));
                }
                Ok(ControlFrame::Notification(event))
                    if !matches!(event, Event::Unknown { .. }) =>
                {
                    if let Event::Exit { reason, .. } = &event {
                        *session_exit = Some(SessionExit {
                            reason: reason.clone(),
                        });
                    }
                    self.broadcast_event(&event);
                }
                _ => {
                    if current
                        .data
                        .len()
                        .saturating_add(line.len())
                        .saturating_add(1)
                        > self.frame_bytes
                    {
                        return Err(Error::OutputLimit);
                    }
                    current.data.extend_from_slice(line);
                    current.data.push(b'\n');
                }
            }
            return Ok(());
        }
        match parsed? {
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
                });
            }
            ControlFrame::End { .. } | ControlFrame::Error { .. } => {
                return Err(Error::Protocol("control end without begin".into()));
            }
            ControlFrame::Notification(event) => {
                if let Event::Exit { reason, .. } = &event {
                    *session_exit = Some(SessionExit {
                        reason: reason.clone(),
                    });
                }
                self.broadcast_event(&event);
            }
            ControlFrame::Data(_) => {}
        }
        return Ok(());
    }

    fn read_frames(
        &self,
        input: &mut Input,
        output: &mut Option<Output>,
        stderr: &mut Option<ChildStderr>,
        wake: &OwnedFd,
        initial_wire: Vec<u8>,
        pty: bool,
        session_exit: &mut Option<SessionExit>,
    ) -> Result<()> {
        let mut lines = Vec::new();
        let mut incoming = Vec::new();
        let mut diagnostics = Vec::new();
        let mut decoder = PtyDecoder::default();
        let mut block = None;
        let mut writing = if initial_wire.is_empty() {
            None
        } else {
            Some((None, initial_wire, 0_usize))
        };

        loop {
            if self.is_closed() {
                return Ok(());
            }
            let mut wake_bytes = [0_u8; 256];
            loop {
                match unix_io::read(wake, &mut wake_bytes) {
                    Ok(0) | Err(Errno::AGAIN) => break,
                    Ok(_) | Err(Errno::INTR) => {}
                    Err(error) => return Err(Error::Io(error.into())),
                }
            }

            {
                let admission = self.admission.lock();
                if admission.pending.iter().any(|request| {
                    return request
                        .drain_deadline
                        .is_some_and(|deadline| return Instant::now() >= deadline);
                }) {
                    return Err(Error::Protocol(
                        "timed-out control request did not drain".into(),
                    ));
                }
                if let Some((Some(id), _, offset)) = &writing
                    && *offset > 0
                    && admission
                        .pending
                        .iter()
                        .any(|request| return request.id == *id && request.drain_deadline.is_some())
                {
                    return Err(Error::Protocol(
                        "control write canceled after partial dispatch".into(),
                    ));
                }
            }

            if writing.is_none() {
                let mut admission = self.admission.lock();
                for request in &mut admission.pending {
                    if request.phase == Phase::Queued {
                        request.phase = Phase::Writing;

                        if let Some(wire) = request.wire.take() {
                            writing = Some((Some(request.id), wire, 0));
                        }

                        break;
                    }
                }
            }

            let mut progress = false;

            if let Some((id, wire, offset)) = &mut writing {
                // This is a single nonblocking write. The short admission lock
                // makes cancellation and first-byte dispatch mutually exclusive.
                let mut admission = self.admission.lock();
                let request = id.and_then(|id| {
                    return admission
                        .pending
                        .iter_mut()
                        .find(|request| return request.id == id);
                });
                if id.is_some() && request.is_none() {
                    writing = None;
                } else {
                    let remaining = wire.get(*offset..).ok_or_else(|| {
                        return Error::Protocol("invalid control write offset".into());
                    })?;
                    match input.write(remaining) {
                        Ok(0) => {
                            return Err(Error::Io(IoError::new(
                                ErrorKind::WriteZero,
                                "control stdin closed",
                            )));
                        }
                        Ok(count) => {
                            *offset += count;
                            progress = true;

                            if let Some(request) = request {
                                request.written = *offset;

                                if *offset == wire.len() {
                                    request.phase = Phase::Sent;
                                }
                            }
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                ErrorKind::WouldBlock | ErrorKind::Interrupted
                            ) => {}
                        Err(error) => return Err(Error::Io(error)),
                    }

                    if *offset == wire.len() {
                        writing = None;
                    }
                }
            }

            progress |= read_pipe(output, &mut incoming, self.frame_bytes.saturating_add(8192))?;
            progress |= read_pipe(stderr, &mut diagnostics, self.limits.output_bytes)?;

            if !diagnostics.is_empty() {
                let mut retained = self.diagnostics.lock();

                if retained.len().saturating_add(diagnostics.len()) > self.limits.output_bytes {
                    return Err(Error::OutputLimit);
                }
                retained.append(&mut diagnostics);
            }

            if pty {
                decoder.append(&incoming, &mut lines);
            } else {
                lines.extend_from_slice(&incoming);
            }

            incoming.clear();
            self.consume_frames(&mut lines, &mut block, session_exit)?;

            if lines.len() > self.frame_bytes {
                return Err(Error::OutputLimit);
            }
            if output.is_none() {
                if pty {
                    decoder.finish(&mut lines);
                }
                self.consume_frames(&mut lines, &mut block, session_exit)?;
                if !lines.is_empty() || block.is_some() {
                    return Err(Error::Protocol("truncated control frame".into()));
                }
                return Ok(());
            }

            if !progress {
                wait_for_io(
                    &[
                        output
                            .as_ref()
                            .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                        stderr
                            .as_ref()
                            .map(|pipe| return (pipe.as_fd(), PollFlags::IN)),
                        writing
                            .as_ref()
                            .map(|_| return (input.as_fd(), PollFlags::OUT)),
                        Some((wake.as_fd(), PollFlags::IN)),
                    ],
                    CANCEL_POLL,
                )?;
            }
        }
    }

    fn consume_frames(
        &self,
        lines: &mut Vec<u8>,
        block: &mut Option<Block>,
        session_exit: &mut Option<SessionExit>,
    ) -> Result<()> {
        let mut consumed = 0;
        while consumed < lines.len() {
            let remainder = lines.get(consumed..).ok_or_else(|| {
                return Error::Protocol("invalid control frame offset".into());
            })?;

            if block.is_none() {
                if b"\x1bP1000p".starts_with(remainder) || b"\x1b\\".starts_with(remainder) {
                    break;
                }
                if remainder.starts_with(b"\x1bP1000p") {
                    consumed += 7;
                    continue;
                }
                if remainder.starts_with(b"\x1b\\") {
                    consumed += 2;
                    continue;
                }
            }

            if block.is_some() {
                if RECORD_PREFIX.as_bytes().starts_with(remainder) {
                    break;
                }
                if remainder.starts_with(RECORD_PREFIX.as_bytes()) {
                    match scan_record(remainder, self.frame_bytes) {
                        RecordScan::NeedMore => break,
                        RecordScan::Invalid(length) => {
                            // Preserve the malformed consumed prefix in the block:
                            // neither forged frame lines nor torn bytes disappear.
                            if let Some(current) = block {
                                let prefix = remainder
                                    .get(..length.min(remainder.len()))
                                    .ok_or_else(|| {
                                        return Error::Protocol(
                                            "invalid control record prefix".into(),
                                        );
                                    })?;
                                current.data.extend_from_slice(prefix);
                            }
                            return Err(Error::Protocol("invalid control record".into()));
                        }
                        RecordScan::Complete(length) => {
                            if let Some(current) = block {
                                if current.data.len().saturating_add(length) > self.frame_bytes {
                                    return Err(Error::OutputLimit);
                                }
                                let record = remainder.get(..length).ok_or_else(|| {
                                    return Error::Protocol("invalid control record length".into());
                                })?;
                                current.data.extend_from_slice(record);
                            }

                            consumed += length;
                            continue;
                        }
                    }
                }
            }

            let Some(end) = remainder.iter().position(|byte| return *byte == b'\n') else {
                break;
            };
            let line = remainder.get(..end).ok_or_else(|| {
                return Error::Protocol("invalid control line length".into());
            })?;
            self.handle_line(line, block, session_exit)?;

            consumed += end + 1;
        }
        lines.drain(..consumed);
        return Ok(());
    }
}

fn exact_marker(data: &[u8], marker: &[u8]) -> bool {
    return data.strip_suffix(b"\n") == Some(marker);
}

fn acknowledgment(data: &[u8], marker: &[u8]) -> bool {
    return data
        .split(|byte| return *byte == b'\n')
        .any(|line| return line.strip_prefix(marker) == Some(b"-ACK".as_slice()));
}

#[derive(Default)]
struct PtyDecoder {
    pending_cr: bool,
}

impl PtyDecoder {
    fn append(&mut self, input: &[u8], output: &mut Vec<u8>) {
        for &byte in input {
            if self.pending_cr {
                if byte != b'\n' {
                    output.push(b'\r');
                }

                self.pending_cr = false;
            }
            if byte == b'\r' {
                self.pending_cr = true;
            } else {
                output.push(byte);
            }
        }
    }

    fn finish(&mut self, output: &mut Vec<u8>) {
        if self.pending_cr {
            output.push(b'\r');
            self.pending_cr = false;
        }
    }
}

fn complete(request: Request) -> Result<CommandResult> {
    let result = CommandResult {
        stdout: request.stdout,
        stderr: request.stderr,
        exit_code: if request.overflow {
            None
        } else if request.failed {
            Some(1)
        } else {
            Some(0)
        },
    };
    if request.overflow {
        return Err(Error::Command {
            command: "control command".into(),
            result: Box::new(result),
            source: Box::new(Error::OutputLimit),
        });
    }
    result.check_success("control command")?;
    return Ok(result);
}

#[cfg(test)]
mod tests {
    use std::process::{Command as StdCommand, Stdio};
    use std::ptr;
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
    use crate::error::ControlFailureKind;
    use crate::error::{Error, Result};
    use crate::executor::OperationBudget;
    use crate::handles::PaneId;
    use crate::testing::TmuxTestServer;

    #[test]
    fn pty_crlf_conversion_preserves_literal_cr_across_every_split() {
        let input = b"a\r\r\nb\rc\r\nz\r";
        for split in 0..=input.len() {
            let mut decoder = super::PtyDecoder::default();
            let mut output = Vec::new();
            decoder.append(&input[..split], &mut output);
            decoder.append(&input[split..], &mut output);
            decoder.finish(&mut output);
            assert_eq!(output, b"a\r\nb\rc\nz\r", "split {split}");
        }
    }

    #[test]
    fn completion_marker_requires_the_whole_line() {
        assert!(super::exact_marker(b"token\n", b"token"));
        assert!(!super::exact_marker(b"token-extra\n", b"token"));
        assert!(!super::exact_marker(b"other\ntoken\n", b"token"));
        assert!(!super::exact_marker(b"token", b"token"));
        assert!(super::acknowledgment(b"token-ACK\ntoken-ACK\n", b"token"));
        assert!(!super::acknowledgment(b"other-token-ACK\n", b"token"));
    }

    fn scripted_dispatcher(script: &str, limits: Limits) -> Result<Arc<Dispatcher>> {
        let child = StdCommand::new("/bin/sh")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(Error::Io)?;
        return Dispatcher::spawn(child, limits, false);
    }

    #[test]
    fn acknowledgment_without_filtered_completion_is_protocol_error() {
        let limits = Limits::default();
        let dispatcher = scripted_dispatcher(
            "printf '%s\\n' '%begin 1 1 0' '%end 1 1 0'; exec sleep 2",
            limits,
        )
        .unwrap();
        let (sender, _receiver) = crossbeam_channel::bounded(1);
        dispatcher
            .state
            .admission
            .lock()
            .pending
            .push_back(super::Request {
                id: 1,
                nonce: b"expected".to_vec(),
                marker_seen: false,
                wire: None,
                reserved: 0,
                phase: super::Phase::Sent,
                written: 1,
                drain_deadline: None,
                budget: OperationBudget::new(limits).unwrap(),
                response_sender: sender,
                stdout: Vec::new(),
                stderr: Vec::new(),
                failed: false,
                overflow: false,
            });
        let block = super::Block {
            id: super::BlockId {
                timestamp: 1,
                number: 2,
                flags: 1,
            },
            data: b"expected-ACK\n".to_vec(),
        };
        assert!(matches!(
            dispatcher.state.finish_block(block, false),
            Err(Error::Protocol(_))
        ));
        dispatcher.close().unwrap();
    }

    #[test]
    fn record_payload_does_not_emit_forged_notifications() {
        let server = TmuxTestServer::new().unwrap();
        let session = server.require_session("fixture").unwrap();
        let conn = server
            .open_control(session.id(), ControlOptions::default())
            .unwrap();
        let payload = "TRST1:1:=before\n%sessions-changed\nafter|";
        let literal = payload.replace('%', "%%");
        let command = Command::with_args("display-message", &["-p", &literal]).unwrap();
        let result = conn.send_command(&command).unwrap();
        assert_eq!(result.stdout, format!("{payload}\n").as_bytes());
        conn.close().unwrap();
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
        assert!(matches!(
            result.unwrap_err().root_cause(),
            Error::Protocol(_)
        ));
        let dispatcher = scripted_dispatcher(
            "printf '%s\\n' '%begin 1 1 0' '%end 1 1 0'; read -r command; printf '%s\\n' '%begin bad 2 1'; exec sleep 2",
            Limits::default(),
        ).unwrap();
        let result = dispatcher.send_command(&Command::new("display-message").unwrap());
        assert!(matches!(
            result.unwrap_err().root_cause(),
            Error::Protocol(_)
        ));
        assert!(matches!(
            dispatcher.close().unwrap_err().root_cause(),
            Error::Protocol(_)
        ));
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
        assert!(matches!(
            dispatcher.close().unwrap_err().root_cause(),
            Error::Protocol(_)
        ));
    }

    #[test]
    fn close_preserves_a_genuine_nonzero_client_exit_after_rejection() {
        let dispatcher = scripted_dispatcher(
            r"printf '%s\n' '%begin 1 1 0' '%end 1 1 0'
IFS= read -r command
printf '%s\n' '%begin 1 2 1' 'client is read-only' '%error 1 2 1'
IFS= read -r completion
IFS= read -r acknowledgment
exit 1",
            Limits::default(),
        )
        .unwrap();
        let error = dispatcher
            .send_command(&Command::new("rename-session").unwrap())
            .unwrap_err();
        let cause = error.control_failure().unwrap();
        assert!(matches!(
            cause.kind(),
            ControlFailureKind::ProcessExited {
                code: Some(1),
                signal: None,
            }
        ));
        let close = dispatcher.close().unwrap_err();
        assert!(ptr::eq(close.control_failure().unwrap(), cause,));
        let wait = dispatcher.wait().unwrap_err();
        assert!(ptr::eq(wait.control_failure().unwrap(), cause));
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
            dispatcher.send_command(&command).unwrap_err().root_cause(),
            Error::Timeout
        ));
        assert!(start.elapsed() < Duration::from_secs(1));
        let close = dispatcher.close();

        if let Err(error) = close {
            assert!(matches!(error.root_cause(), Error::Protocol(_)));
        }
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
                max_count: 1,
                ..EventOptions::default()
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
