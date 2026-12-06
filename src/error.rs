//! Error types for tmux operations.

use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::result::Result as StdResult;
use std::string::FromUtf8Error;
use std::sync::Arc;

use crate::command::CommandResult;
use crate::input::CaptureResult;

/// Immutable classification of a terminated control connection.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ControlFailureKind {
    /// Explicit connection closure.
    Closed,
    /// The attached session exited cleanly.
    SessionExited {
        /// Reason reported by tmux, when available.
        reason: Option<String>,
    },
    /// The owned tmux client exited.
    ProcessExited {
        /// Exit status code, when the client exited normally.
        code: Option<i32>,
        /// Terminating signal number, when the client was signaled.
        signal: Option<i32>,
    },
    /// Invalid control framing.
    Protocol,
    /// A bounded output allowance was exceeded.
    OutputLimit,
    /// An underlying I/O operation failed.
    Io,
    /// Cleanup has not finished within its deadline.
    ShutdownIncomplete,
    /// The worker unwound.
    WorkerPanicked,
}

/// Shared original terminal cause and bounded diagnostics of a control connection.
#[derive(Debug)]
pub struct ControlFailure {
    kind: ControlFailureKind,
    source: Option<Error>,
    stderr: Vec<u8>,
}

impl ControlFailure {
    pub(crate) fn new(kind: ControlFailureKind, source: Option<Error>, stderr: Vec<u8>) -> Self {
        return Self {
            kind,
            source,
            stderr,
        };
    }

    /// Returns the terminal classification.
    #[must_use]
    pub fn kind(&self) -> &ControlFailureKind {
        return &self.kind;
    }

    /// Returns bounded, byte-preserving client diagnostics.
    #[must_use]
    pub fn stderr(&self) -> &[u8] {
        return &self.stderr;
    }
}

impl fmt::Display for ControlFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(source) = &self.source {
            return write!(f, "control connection terminated: {source}");
        }
        return write!(f, "control connection terminated: {:?}", self.kind);
    }
}

impl StdError for ControlFailure {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        return self
            .source
            .as_ref()
            .map(|source| return source as &dyn StdError);
    }
}

/// The primary error enum returned by tmux operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Indicates `$TMUX` is missing from the environment when ambient discovery was requested.
    #[error("not inside tmux")]
    NotInsideTmux,

    /// Indicates no tmux daemon is listening on the selected socket endpoint.
    #[error("no server on selected endpoint")]
    NoServer,

    /// Indicates the target session, window, pane, client, or buffer does not exist.
    #[error("object not found: {0}")]
    NotFound(String),

    /// Indicates tmux refused to create an object because its name is already in use.
    #[error("object already exists: {0}")]
    AlreadyExists(String),

    /// Indicates an unqualified target matched multiple objects.
    #[error("ambiguous target: {0}")]
    AmbiguousTarget(String),

    /// Indicates a handle lacks provenance or refers to an invalid or stale ID.
    #[error("invalid handle: {0}")]
    InvalidHandle(String),

    /// Indicates an invalid parameter (out of range, etc.).
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// Indicates an invalid object name or identifier.
    #[error("invalid {kind} name: {value:?}")]
    InvalidName {
        /// The kind of name that was invalid (e.g. "session", "window", "key").
        kind: &'static str,
        /// The invalid string value.
        value: String,
    },

    /// Indicates an invalid parameter whose underlying conversion failed.
    #[error("invalid argument: {message}")]
    InvalidArgumentSource {
        /// Why the parameter is invalid.
        message: String,
        /// The failed conversion.
        #[source]
        source: Box<dyn StdError + Send + Sync>,
    },

    /// Indicates a parameter contains an illegal embedded NUL byte.
    #[error("{field} contains NUL byte")]
    ContainsNul {
        /// The field or parameter name.
        field: &'static str,
    },

    /// Indicates the daemon PID, start time, or socket changed since handle creation.
    #[error("daemon identity changed")]
    ServerChanged,

    /// Indicates the window at the target session slot index changed or was unlinked.
    #[error("window link changed")]
    LinkChanged,

    /// Indicates a pane changed incarnation, state, or observed session membership.
    #[error("pane identity changed")]
    PaneChanged,

    /// Indicates the target client terminal disconnected or changed identity.
    #[error("client identity changed")]
    ClientChanged,

    /// Indicates a feature, option, or flag is not supported by this tmux version.
    #[error("unsupported feature or version: {0}")]
    Unsupported(String),

    /// Indicates the operation cannot run over the active transport.
    #[error("unsupported execution transport: {0}")]
    TransportUnsupported(String),

    /// Indicates command output exceeded configured [`crate::Limits::output_bytes`].
    #[error("output byte limit exceeded")]
    OutputLimit,

    /// Indicates payload sent to tmux exceeded configured [`crate::Limits::input_bytes`].
    #[error("input byte limit exceeded")]
    InputLimit,

    /// Indicates resource queue or reservation capacity was exceeded.
    #[error("resource reservation cannot fit: {0}")]
    ResourceLimit(String),

    /// Indicates malformed control framing or an unexpected wire response.
    #[error("invalid control protocol: {0}")]
    Protocol(String),

    /// Indicates structurally malformed framed record data.
    #[error("invalid record: {0}")]
    Record(String),

    /// Indicates malformed protocol data whose underlying conversion or read failed.
    #[error("invalid control protocol: {message}")]
    ProtocolSource {
        /// The protocol field or read that failed.
        message: String,
        /// The original conversion or I/O error.
        #[source]
        source: Box<dyn StdError + Send + Sync>,
    },

    /// Indicates an invalid UTF-8 field in a framed tmux record.
    #[error("invalid UTF-8 in tmux record")]
    RecordEncoding(#[source] FromUtf8Error),

    /// Indicates an event subscription overflowed its buffer capacity and events were lost.
    #[error("subscription events lost")]
    EventsLost,

    /// Indicates the connection or event stream is closed.
    #[error("closed")]
    Closed,

    /// Retains one shared terminal cause for every observer of a control connection.
    #[error("{cause}")]
    ControlTerminated {
        /// The immutable original terminal cause.
        #[source]
        cause: Arc<ControlFailure>,
    },

    /// Indicates connection teardown timed out before background workers exited.
    #[error("shutdown incomplete")]
    ShutdownIncomplete,

    /// Indicates multiple concurrent reads were attempted on an event stream.
    #[error("concurrent event reads")]
    ConcurrentRead,

    /// Indicates contradictory observation state during snapshot or query operations.
    #[error("inconsistent observation: {0}")]
    Inconsistent(String),

    /// Indicates an operation or command timed out.
    #[error("timed out")]
    Timeout,

    /// Indicates an underlying I/O error occurred while interacting with the tmux process or socket.
    #[error("io error: {0}")]
    Io(#[from] io::Error),

    /// Indicates an otherwise unclassified tmux command failure.
    #[error("tmux command failed")]
    CommandFailed,

    /// Retains bounded process diagnostics and status alongside the classified cause.
    #[error("command '{command}' failed: {source}")]
    Command {
        /// The semantic command label, without argument payloads.
        command: String,
        /// The observed output and termination status.
        result: Box<CommandResult>,
        /// The underlying classified failure.
        #[source]
        source: Box<Error>,
    },

    /// Retains partial terminal output and title after a failed capture.
    #[error("capture failed: {source}")]
    Capture {
        /// The capture data observed before failure.
        result: Box<CaptureResult>,
        /// The underlying failure.
        #[source]
        source: Box<Error>,
    },

    /// Retains the original failure when cleanup also fails.
    #[error("{primary}; cleanup failed: {cleanup}")]
    Cleanup {
        /// The failure that caused cleanup.
        #[source]
        primary: Box<Error>,
        /// The additional cleanup failure.
        cleanup: Box<Error>,
    },

    /// Wraps an error from a mutating operation with side-effect outcome information.
    #[error("{operation}: {source}")]
    Operation {
        /// Name of the operation that failed.
        operation: String,
        /// Side-effect knowledge of the operation.
        outcome: Outcome,
        /// The underlying error.
        #[source]
        source: Box<Error>,
    },
}

/// Specialized [`Result`] type alias for tmux operations.
pub type Result<T, E = Error> = StdResult<T, E>;

/// Classifies a tmux object type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    /// A tmux session object.
    Session,
    /// A shared tmux window object.
    Window,
    /// A pane object within a window.
    Pane,
    /// An attached client terminal object.
    Client,
    /// A window slot membership within a specific session.
    WindowLink,
}

impl fmt::Display for ObjectKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session => return write!(f, "session"),
            Self::Window => return write!(f, "window"),
            Self::Pane => return write!(f, "pane"),
            Self::Client => return write!(f, "client"),
            Self::WindowLink => return write!(f, "window-link"),
        }
    }
}

/// Describes what is known about whether a requested mutation took effect on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Effect {
    /// Indicates the command was never dispatched to tmux; no server state changed.
    #[default]
    NotSent,

    /// Indicates the command was sent or partially processed, but an error
    /// occurred before confirmation. The mutation may have taken effect on the server.
    Unknown,

    /// Indicates the mutation was observed or confirmed to have succeeded on the server.
    Confirmed,

    /// Indicates the server explicitly rejected the command without modifying state.
    Rejected,
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent => return write!(f, "not-sent"),
            Self::Unknown => return write!(f, "unknown"),
            Self::Confirmed => return write!(f, "confirmed"),
            Self::Rejected => return write!(f, "rejected"),
        }
    }
}

/// Records the outcome of an individual step in a batch operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepOutcome {
    /// 0-based index of the step in the batch.
    pub index: usize,
    /// The effect of this individual step.
    pub effect: Effect,
}

/// Identity information recovered for an object created during an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedObject {
    /// The kind of object created.
    pub kind: ObjectKind,
    /// The raw canonical identifier of the created object (e.g. `"$0"`, `"@1"`, `"%2"`).
    pub raw_id: String,
}

/// Details the side-effect knowledge of an operation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    /// The overall effect of the operation.
    pub effect: Effect,
    /// Per-step outcomes for batch operations.
    pub steps: Vec<StepOutcome>,
    /// Objects confirmed created even if the overall operation failed.
    pub created: Vec<CreatedObject>,
}

impl Outcome {
    /// Creates a new outcome with the given effect.
    #[must_use]
    pub const fn new(effect: Effect) -> Self {
        return Self {
            effect,
            steps: Vec::new(),
            created: Vec::new(),
        };
    }

    /// Attaches recovered created objects to this outcome.
    #[must_use]
    pub fn with_created(mut self, created: Vec<CreatedObject>) -> Self {
        self.created = created;
        return self;
    }

    /// Attaches per-step outcomes to this outcome.
    #[must_use]
    pub fn with_steps(mut self, steps: Vec<StepOutcome>) -> Self {
        self.steps = steps;
        return self;
    }
}

impl Error {
    pub(crate) fn protocol_source(
        message: impl Into<String>,
        source: impl StdError + Send + Sync + 'static,
    ) -> Self {
        return Self::ProtocolSource {
            message: message.into(),
            source: Box::new(source),
        };
    }

    pub(crate) fn invalid_argument_source(
        message: impl Into<String>,
        source: impl StdError + Send + Sync + 'static,
    ) -> Self {
        return Self::InvalidArgumentSource {
            message: message.into(),
            source: Box::new(source),
        };
    }

    pub(crate) fn relabel_command(mut self, name: &str) -> Self {
        if let Self::Command { command, .. } = &mut self {
            *command = name.to_string();
        }
        return self;
    }

    fn wrapped_source(&self) -> Option<&Error> {
        return match self {
            Self::Operation { source, .. }
            | Self::Command { source, .. }
            | Self::Capture { source, .. } => Some(source),
            Self::Cleanup { primary, .. } => Some(primary),
            Self::ControlTerminated { cause } => cause.source.as_ref(),
            _ => None,
        };
    }

    pub(crate) fn replace_root_cause(self, replacement: Error) -> Error {
        return match self {
            Self::Operation {
                operation,
                outcome,
                source,
            } => Self::Operation {
                operation,
                outcome,
                source: Box::new(source.replace_root_cause(replacement)),
            },
            Self::Command {
                command,
                result,
                source,
            } => Self::Command {
                command,
                result,
                source: Box::new(source.replace_root_cause(replacement)),
            },
            Self::Capture { result, source } => Self::Capture {
                result,
                source: Box::new(source.replace_root_cause(replacement)),
            },
            Self::Cleanup { primary, cleanup } => Self::Cleanup {
                primary: Box::new(primary.replace_root_cause(replacement)),
                cleanup,
            },
            _ => replacement,
        };
    }

    /// Returns the underlying root error, unwrapping diagnostic and operation envelopes.
    #[must_use]
    pub fn root_cause(&self) -> &Error {
        let mut curr = self;
        while let Some(source) = curr.wrapped_source() {
            curr = source;
        }
        return curr;
    }

    /// Returns the outcome of the mutating operation if this is an [`Error::Operation`].
    #[must_use]
    pub fn outcome(&self) -> Option<&Outcome> {
        return match self {
            Self::Operation { outcome, .. } => Some(outcome),
            _ => self.wrapped_source().and_then(Self::outcome),
        };
    }

    /// Returns the effect of the mutating operation if known, or [`Effect::NotSent`].
    #[must_use]
    pub fn effect(&self) -> Effect {
        return self.outcome().map_or(Effect::NotSent, |o| return o.effect);
    }

    /// Returns any created objects recovered after a failed mutating operation.
    #[must_use]
    pub fn created_objects(&self) -> &[CreatedObject] {
        return self.outcome().map_or(&[], |o| return o.created.as_slice());
    }

    /// Returns the bounded command result retained by this error or its primary cause.
    #[must_use]
    pub fn command_result(&self) -> Option<&CommandResult> {
        return match self {
            Self::Command { result, .. } => Some(result),
            _ => self.wrapped_source().and_then(Self::command_result),
        };
    }

    /// Returns partial capture output retained by this error or its primary cause.
    #[must_use]
    pub fn capture_result(&self) -> Option<&CaptureResult> {
        return match self {
            Self::Capture { result, .. } => Some(result),
            _ => self.wrapped_source().and_then(Self::capture_result),
        };
    }

    /// Returns the original control termination cause through diagnostic envelopes.
    #[must_use]
    pub fn control_failure(&self) -> Option<&ControlFailure> {
        return match self {
            Self::ControlTerminated { cause } => Some(cause),
            _ => self.wrapped_source().and_then(Self::control_failure),
        };
    }

    /// Returns exact bounded standard error bytes retained by a command envelope.
    #[must_use]
    pub fn stderr(&self) -> Option<&[u8]> {
        return self
            .command_result()
            .map(|result| return result.stderr.as_slice())
            .or_else(|| return self.control_failure().map(ControlFailure::stderr));
    }

    /// Returns whether this error or its underlying cause indicates an object was not found.
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        return matches!(self.root_cause(), Self::NotFound(_));
    }

    /// Returns whether this error or its underlying cause indicates an object already exists.
    #[must_use]
    pub fn is_already_exists(&self) -> bool {
        return matches!(self.root_cause(), Self::AlreadyExists(_));
    }

    /// Wraps this error in an [`Error::Operation`] with the given operation name and outcome.
    #[must_use]
    pub fn into_operation(self, operation: impl Into<String>, outcome: Outcome) -> Self {
        return Self::Operation {
            operation: operation.into(),
            outcome,
            source: Box::new(self),
        };
    }
}
