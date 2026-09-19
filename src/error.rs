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
    #[error("tmux command '{command}' failed with code {exit_code:?}: {stderr}")]
    CommandFailed {
        /// The command string that failed.
        command: String,
        /// The process exit code if available.
        exit_code: Option<i32>,
        /// Standard error output.
        stderr: String,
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
