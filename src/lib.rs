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

pub mod access;
pub mod attach;
pub mod batch;
pub mod buffers;
pub mod capture;
pub mod clients;
pub mod command;
pub mod config;
pub mod control;
pub mod coordination;
pub mod create;
pub mod current;
pub mod discovery;
pub mod environment;
pub mod error;
pub(crate) mod executor;
pub(crate) mod guard;
pub mod handles;
pub mod hooks;
pub mod input;
pub mod layout;
pub mod managed_control;
pub mod operations;
pub mod options;
pub mod query;
pub mod read;
pub mod records;
pub mod reports;
pub mod server;
pub mod snapshot;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod version;
pub(crate) mod wire;

// Re-exports of primary types
pub use access::{AccessEntry, AccessOptions};
pub use attach::{AttachOptions, PreparedCommand};
pub use batch::{Batch, SelectPaneOptions, SelectWindowOptions, SwitchOptions};
pub use buffers::{BufferInfo, BufferRef, PasteOptions, SetBufferOptions};
pub use capture::PaneCapture;
pub use clients::{
    ClientFlag, DisplayPanesOptions, Menu, MenuItem, MenuOptions, MessageOptions, PopupOptions,
    PromptOptions, RefreshOptions,
};
pub use command::{
    Command, CommandArg, CommandResult, CommandSequence, ParsedCommandLine, RootActionKind,
    RunOptions, parse_command_line, parse_sequence,
};
pub use config::{
    Config, DEFAULT_COMMAND_TIMEOUT, DEFAULT_CONCURRENT, DEFAULT_INPUT_BYTES, DEFAULT_OUTPUT_BYTES,
    Endpoint, Limits, LogLevel, Socket, StartPolicy, Utf8Mode,
};
pub use control::{
    ControlConnection, ControlFailure, ControlFailureKind, ControlNewSessionOptions,
    ControlOptions, Event, EventOptions, EventStream, PaneOutputAction, PaneOutputSetting,
    RecvError, RecvTimeoutError, SubscriptionTarget,
};
pub use coordination::{ChannelWait, RunShellOptions, SourceOptions};
pub use create::{
    Direction, NewSessionOptions, NewWindowOptions, Placement, Program, RespawnOptions, Size,
    SplitOptions, SplitSize,
};
pub use current::{
    CurrentSession, EnvironmentDiscovery, current, current_from, discover_environment,
    parse_environment,
};
pub use discovery::{discover_servers, discover_sockets};
pub use environment::{
    EnvironmentEntry, EnvironmentScope, EnvironmentValue, GetEnvironmentOptions,
    ListEnvironmentOptions,
};
pub use error::{CreatedObject, Effect, Error, ObjectKind, Outcome, Result, StepOutcome};
pub use handles::{
    Client, ClientName, Pane, PaneId, Session, SessionId, Window, WindowId, WindowLink,
};
pub use hooks::{
    BindOptions, BindingInfo, BindingNote, BindingsOptions, CommandPayload, HookEntry, HookScope,
    UnbindOptions,
};
pub use input::{
    CaptureOptions, CaptureResult, CaptureScreen, CopyAction, CopyModeOptions, Key, SendKeysOptions,
};
pub use layout::{Layout, ResizeDirection};
pub use managed_control::{ManagedControl, ManagedControlOptions};
pub use operations::{BreakPaneOptions, JoinOptions, PipeOptions};
pub use options::*;
pub use query::QueryOptions;
pub use read::{
    EnvironmentReadRequest, EnvironmentReadTarget, OptionListRequest, OptionReadRequest,
    OptionReadTarget, ReadRequest, ReadResult, RecordQuery, RecordSet,
};
pub use records::{ClientInfo, PaneInfo, SelectionInfo, SessionInfo, WindowInfo, WindowLinkInfo};
pub use reports::MessagesOptions;
pub use server::{
    Server, ServerIdentity, ServerInfo, Transport, TransportSupport, resolve_endpoint,
};
pub use snapshot::{Consistency, MissingReference, Snapshot};
#[cfg(any(test, feature = "testing"))]
pub use testing::TmuxTestServer;
pub use version::{Version, parse_version};

/// Returns this package's Cargo name.
#[must_use]
pub const fn package_name() -> &'static str {
    return env!("CARGO_PKG_NAME");
}
