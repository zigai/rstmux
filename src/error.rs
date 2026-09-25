//! Error types for tmux operations.

use std::fmt;
use std::io::Error as IoError;
use std::result::Result as StdResult;

/// The primary error enum returned by tmux operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Indicates `$TMUX` is missing from the environment when ambient discovery was requested.
    #[error("tmux: not inside tmux")]
    NotInsideTmux,

    /// Indicates no tmux daemon is listening on the selected socket endpoint.
    #[error("tmux: no server on selected endpoint")]
    NoServer,

    /// Indicates the target session, window, pane, client, or buffer does not exist.
    #[error("tmux: object not found: {0}")]
    NotFound(String),

    /// Indicates tmux refused to create an object because its name is already in use.
    #[error("tmux: object already exists: {0}")]
    AlreadyExists(String),

    /// Indicates an unqualified target matched multiple objects.
    #[error("tmux: ambiguous target: {0}")]
    AmbiguousTarget(String),

    /// Indicates a handle lacks provenance or refers to an invalid or stale ID.
    #[error("tmux: invalid handle: {0}")]
    InvalidHandle(String),

    /// Indicates an invalid parameter (out of range, NUL byte, etc.).
    #[error("tmux: invalid argument: {0}")]
    InvalidArgument(String),

    /// Indicates the daemon PID, start time, or socket changed since handle creation.
    #[error("tmux: daemon identity changed")]
    ServerChanged,

    /// Indicates the window at the target session slot index changed or was unlinked.
    #[error("tmux: window link changed")]
    LinkChanged,

    /// Indicates the target client terminal disconnected or changed identity.
    #[error("tmux: client identity changed")]
    ClientChanged,

    /// Indicates a feature, option, or flag is not supported by this tmux version.
    #[error("tmux: unsupported feature or version: {0}")]
    Unsupported(String),

    /// Indicates the operation cannot run over the active transport.
    #[error("tmux: unsupported execution transport: {0}")]
    TransportUnsupported(String),

    /// Indicates command output exceeded configured [`crate::Limits::output_bytes`].
    #[error("tmux: output byte limit exceeded")]
    OutputLimit,

    /// Indicates payload sent to tmux exceeded configured [`crate::Limits::input_bytes`].
    #[error("tmux: input byte limit exceeded")]
    InputLimit,

    /// Indicates resource queue or reservation capacity was exceeded.
    #[error("tmux: resource reservation cannot fit: {0}")]
    ResourceLimit(String),

    /// Indicates malformed control framing or an unexpected wire response.
    #[error("tmux: invalid control protocol: {0}")]
    Protocol(String),

    /// Indicates an event subscription overflowed its buffer capacity and events were lost.
    #[error("tmux: subscription events lost")]
    EventsLost,

    /// Indicates the connection or event stream is closed.
    #[error("tmux: closed")]
    Closed,

    /// Indicates connection teardown timed out before background workers exited.
    #[error("tmux: shutdown incomplete")]
    ShutdownIncomplete,

    /// Indicates multiple concurrent reads were attempted on an event stream.
    #[error("tmux: concurrent event reads")]
    ConcurrentRead,

    /// Indicates contradictory observation state during snapshot or query operations.
    #[error("tmux: inconsistent observation: {0}")]
    Inconsistent(String),

    /// Indicates an underlying I/O error occurred while interacting with the tmux process or socket.
    #[error("tmux I/O error: {0}")]
    Io(#[from] IoError),

    /// Indicates a tmux command process exited with an error status.
    #[error("tmux command '{command}' failed (exit code {exit_code:?})")]
    CommandFailed {
        /// The command string that failed.
        command: String,
        /// The process exit code if available.
        exit_code: Option<i32>,
        /// Standard error output.
        stderr: String,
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
    /// Creates a new outcome with [`Effect::NotSent`].
    #[must_use]
    pub const fn not_sent() -> Self {
        return Self {
            effect: Effect::NotSent,
            steps: Vec::new(),
            created: Vec::new(),
        };
    }

    /// Creates a new outcome with [`Effect::Unknown`].
    #[must_use]
    pub const fn unknown() -> Self {
        return Self {
            effect: Effect::Unknown,
            steps: Vec::new(),
            created: Vec::new(),
        };
    }

    /// Creates a new outcome with [`Effect::Confirmed`].
    #[must_use]
    pub const fn confirmed() -> Self {
        return Self {
            effect: Effect::Confirmed,
            steps: Vec::new(),
            created: Vec::new(),
        };
    }

    /// Creates a new outcome with [`Effect::Rejected`].
    #[must_use]
    pub const fn rejected() -> Self {
        return Self {
            effect: Effect::Rejected,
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
    /// Returns the underlying root error, unwrapping any operation envelopes.
    #[must_use]
    pub fn root_cause(&self) -> &Error {
        let mut curr = self;
        while let Self::Operation { source, .. } = curr {
            curr = source.as_ref();
        }
        return curr;
    }

    /// Returns the outcome of the mutating operation if this is an [`Error::Operation`].
    #[must_use]
    pub fn outcome(&self) -> Option<&Outcome> {
        return match self {
            Self::Operation { outcome, .. } => Some(outcome),
            _ => None,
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

    /// Returns the standard error output if this error or its underlying cause is a command failure.
    #[must_use]
    pub fn stderr(&self) -> Option<&str> {
        return match self {
            Self::CommandFailed { stderr, .. } => Some(stderr.as_str()),
            Self::Operation { source, .. } => source.stderr(),
            _ => None,
        };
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
