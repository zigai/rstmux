//! Typed observation records returned by tmux query operations.

use std::collections::HashMap;

use crate::handles::{
    Client, ClientName, Pane, PaneID, Session, SessionID, Window, WindowID, WindowLink,
};
use crate::layout::Layout;
use crate::server::Server;

/// Copy-mode selection bounds and coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectionInfo {
    /// 0-based column where selection began.
    pub start_x: usize,
    /// 0-based row where selection began.
    pub start_y: usize,
    /// 0-based column where selection ends.
    pub end_x: usize,
    /// 0-based row where selection ends.
    pub end_y: usize,
    /// Whether rectangular block selection is active.
    pub rectangle: bool,
    /// Scrollback offset in lines from the bottom.
    pub scroll_position: usize,
}

/// Point-in-time snapshot of a tmux session's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// Canonical session ID (e.g. `"$0"`).
    pub id: SessionID,
    /// Session name (`#{session_name}`).
    pub name: String,
    /// Working directory for the session (`#{session_path}`).
    pub path: String,
    /// Creation timestamp in epoch seconds (`#{session_created}`).
    pub created: i64,
    /// Most recent activity timestamp in epoch seconds (`#{session_activity}`).
    pub activity: i64,
    /// Number of client terminals attached to this session.
    pub attached: usize,
    /// Number of windows linked into this session.
    pub window_count: usize,
    /// Session group name if grouped.
    pub group: Option<String>,
    /// Raw unparsed extra fields requested via query options.
    pub raw: HashMap<String, String>,
}

impl SessionInfo {
    /// Returns a [`Session`] handle bound to this session's ID on the given server.
    #[must_use]
    pub fn handle(&self, server: Server) -> Session {
        return Session::from_id(server, self.id.clone());
    }
}

/// Point-in-time snapshot of a tmux window's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// Canonical window ID (e.g. `"@0"`).
    pub id: WindowID,
    /// Window name (`#{window_name}`).
    pub name: String,
    /// Window width in terminal columns.
    pub width: usize,
    /// Window height in terminal rows.
    pub height: usize,
    /// Number of panes inside this window.
    pub pane_count: usize,
    /// Serialized layout geometry.
    pub layout: Layout,
    /// Whether a pane is currently zoomed.
    pub zoomed: bool,
    /// Raw unparsed extra fields requested via query options.
    pub raw: HashMap<String, String>,
}

impl WindowInfo {
    /// Returns a [`Window`] handle bound to this window's ID on the given server.
    #[must_use]
    pub fn handle(&self, server: Server) -> Window {
        return Window::from_id(server, self.id.clone());
    }
}

/// Metadata for a window linked into a specific session slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowLinkInfo {
    /// Parent session ID containing this link.
    pub session_id: SessionID,
    /// Linked window ID.
    pub window_id: WindowID,
    /// Window name at this slot.
    pub window_name: String,
    /// Slot index within the session.
    pub index: usize,
    /// Whether this is the active window in the session.
    pub active: bool,
    /// Tmux status flags for this window (e.g. `"*"`).
    pub flags: String,
    /// Raw unparsed extra fields requested via query options.
    pub raw: HashMap<String, String>,
}

impl WindowLinkInfo {
    /// Returns a [`WindowLink`] handle for this slot.
    #[must_use]
    pub fn handle(&self, server: Server) -> WindowLink {
        return WindowLink::new(
            server,
            self.session_id.clone(),
            self.window_id.clone(),
            self.index,
        );
    }
}

/// Point-in-time snapshot of a tmux pane's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneInfo {
    /// Canonical pane ID (e.g. `"%0"`).
    pub id: PaneID,
    /// Window ID containing this pane.
    pub window_id: WindowID,
    /// Parent session ID if reported.
    pub session_id: Option<SessionID>,
    /// Parent session name if reported.
    pub session_name: Option<String>,
    /// Parent window name if reported.
    pub window_name: Option<String>,
    /// Parent window index if reported.
    pub window_index: Option<usize>,
    /// 0-based index of this pane within its window.
    pub index: usize,
    /// Pane title string (`#{pane_title}`).
    pub title: String,
    /// Working directory reported by tmux (`#{pane_current_path}`).
    pub current_path: String,
    /// Foreground process command name (`#{pane_current_command}`).
    pub current_command: String,
    /// Process ID of the direct child process in this pane.
    pub pid: Option<u32>,
    /// TTY device path assigned to this pane (`#{pane_tty}`).
    pub tty: String,
    /// Pane width in columns.
    pub width: usize,
    /// Pane height in rows.
    pub height: usize,
    /// 0-based column offset within the window.
    pub left: usize,
    /// 0-based row offset within the window.
    pub top: usize,
    /// Whether this pane currently has focus in its window.
    pub active: bool,
    /// Number of scrollback lines retained.
    pub history_size: usize,
    /// Whether rendering on the alternate screen buffer.
    pub alternate: bool,
    /// Whether the child process has terminated.
    pub dead: bool,
    /// Process exit status if dead.
    pub dead_status: Option<i32>,
    /// Cursor column within the pane.
    pub cursor_x: usize,
    /// Cursor row within the pane.
    pub cursor_y: usize,
    /// Active mode name if in a mode (e.g. "copy-mode").
    pub mode: Option<String>,
    /// Copy-mode selection bounds if active.
    pub selection: Option<SelectionInfo>,
    /// Raw unparsed extra fields requested via query options.
    pub raw: HashMap<String, String>,
}

impl PaneInfo {
    /// Returns a [`Pane`] handle bound to this pane's ID on the given server.
    #[must_use]
    pub fn handle(&self, server: Server) -> Pane {
        return Pane::from_id(server, self.id.clone());
    }
}

/// Point-in-time snapshot of an attached tmux client terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    /// Client terminal identifier (e.g. `"/dev/pts/1"`).
    pub name: ClientName,
    /// Client's controlling terminal path.
    pub tty: String,
    /// Client process ID.
    pub pid: Option<u32>,
    /// Client connection timestamp in epoch seconds.
    pub created: i64,
    /// Most recent activity timestamp in epoch seconds.
    pub activity: i64,
    /// Terminal width in cells.
    pub width: usize,
    /// Terminal height in cells.
    pub height: usize,
    /// Session currently displayed on this client.
    pub session_id: Option<SessionID>,
    /// Whether running in control mode (`-C`).
    pub control: bool,
    /// Whether in read-only mode (`-r`).
    pub read_only: bool,
    /// Client status flags (`#{client_flags}`).
    pub flags: Vec<String>,
    /// Raw unparsed extra fields requested via query options.
    pub raw: HashMap<String, String>,
}

impl ClientInfo {
    /// Returns a [`Client`] handle bound to this client's name on the given server.
    #[must_use]
    pub fn handle(&self, server: Server) -> Client {
        return Client::from_name(server, self.name.clone());
    }
}
