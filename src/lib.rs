//! # rstmux
//!
//! A modern, idiomatic Rust library for controlling, inspecting, and automating
//! [tmux](https://github.com/tmux/tmux) sessions, windows, panes, and buffers.
//!
//! ## Features
//!
//! - **Deep tmux coverage**: Sessions, windows, window links, pane splits, layouts, paste buffer stacks, and history capture.
//! - **Control mode streaming**: Connects via tmux control mode (`-C` / `-CC`) for push-based automation and event streams.
//! - **Typed options**: Reads and sets over 100 native tmux options and custom `@user` options across server, session, window, and pane scopes.
//! - **Environment discovery**: Detects the ambient session, window, and pane from `$TMUX` and `$TMUX_PANE`.
//! - **Testing fixtures**: With the `testing` feature, launches isolated tmux daemons via
//!   `testing::TmuxTestServer` for integration tests.

pub mod attach;
pub mod buffers;
pub mod clients;
pub mod command;
pub mod config;
pub mod control;
pub mod coordination;
pub mod create;
pub mod current;
pub mod environment;
pub mod error;
pub(crate) mod executor;
pub(crate) mod guard;
pub mod handles;
pub mod hooks;
pub mod input;
pub mod layout;
pub mod operations;
pub mod options;
pub mod query;
pub mod read;
pub mod records;
pub mod server;
pub mod snapshot;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub(crate) mod wire;

// Re-exports of primary types
pub use attach::{AttachOptions, PreparedCommand};
pub use buffers::{BufferInfo, BufferRef, PasteOptions, SetBufferOptions};
pub use clients::{
    ClientFlag, DisplayPanesOptions, Menu, MenuItem, MenuOptions, PopupOptions, PromptOptions,
    RefreshOptions,
};
pub use command::{
    Command, CommandResult, CommandSequence, ParsedCommandLine, RootActionKind, RunOptions,
    parse_command_line, parse_sequence,
};
pub use config::{
    Config, DEFAULT_COMMAND_TIMEOUT, DEFAULT_CONCURRENT, DEFAULT_INPUT_BYTES, DEFAULT_OUTPUT_BYTES,
    Endpoint, Limits, LogLevel, Socket, StartPolicy, Utf8Mode,
};
pub use control::{
    ControlConnection, ControlNewSessionOptions, ControlOptions, Event, EventOptions, EventStream,
    RecvError, RecvTimeoutError,
};
pub use coordination::SourceOptions;
pub use create::{
    Direction, NewSessionOptions, NewWindowOptions, Placement, Program, RespawnOptions, Size,
    SplitOptions, SplitSize,
};
pub use current::{
    CurrentSession, EnvironmentDiscovery, current, discover_environment, parse_environment,
};
pub use environment::EnvironmentScope;
pub use error::{CreatedObject, Effect, Error, ObjectKind, Outcome, Result, StepOutcome};
pub use handles::{
    Client, ClientName, Pane, PaneId, Session, SessionId, Window, WindowId, WindowLink,
};
pub use hooks::{HookEntry, HookScope};
pub use input::{
    CaptureOptions, CaptureResult, CaptureScreen, CopyAction, CopyModeOptions, Key, SendKeysOptions,
};
pub use layout::{Layout, ResizeDirection};
pub use operations::{BreakPaneOptions, JoinOptions, PipeOptions};
pub use options::{
    ArrayEntry, ArrayUpdate, ListOptionOptions, OptionEntry, PaneOptions, Scope, ServerOptions,
    SessionOptions, SetOptionOptions, WindowOptions,
};
pub use query::QueryOptions;
pub use read::{ReadRequest, ReadResult, RecordQuery, RecordSet};
pub use records::{ClientInfo, PaneInfo, SelectionInfo, SessionInfo, WindowInfo, WindowLinkInfo};
pub use server::{Server, ServerIdentity, ServerInfo, Transport, TransportSupport};
pub use snapshot::{Consistency, MissingReference, Snapshot};
#[cfg(any(test, feature = "testing"))]
pub use testing::TmuxTestServer;

/// Returns this package's Cargo name.
#[must_use]
pub const fn package_name() -> &'static str {
    return env!("CARGO_PKG_NAME");
}
