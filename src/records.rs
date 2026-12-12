//! Typed observation records returned by tmux query operations.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::config::Endpoint;
use crate::error::{Error, Result};
use crate::guard::ClientCheck;
use crate::handles::inner::Handle;
use crate::handles::{
    Client, ClientName, Pane, PaneId, Session, SessionId, Window, WindowId, WindowLink,
};
use crate::layout::Layout;
use crate::server::{Server, ServerIdentity};

/// Provenance retained by an observation independently of any later endpoint probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObservationOrigin {
    pub(crate) identity: ServerIdentity,
    pub(crate) endpoint: Endpoint,
    pub(crate) generation: Option<u64>,
}

impl ObservationOrigin {
    fn handle(&self, server: Server) -> Result<Handle> {
        if server.endpoint() != &self.endpoint
            || server
                .bound_identity()
                .is_some_and(|identity| return identity != &self.identity)
            || server.observation_generation() != self.generation
        {
            return Err(Error::ServerChanged);
        }
        return Ok(Handle::new(server, self.identity.clone()));
    }
}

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
    pub(crate) origin: ObservationOrigin,
    /// Canonical session ID (e.g. `"$0"`).
    pub id: SessionId,
    /// Session name (`#{session_name}`).
    pub name: String,
    /// Working directory for the session (`#{session_path}`).
    pub path: PathBuf,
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
    pub raw: HashMap<String, Vec<u8>>,
}

impl SessionInfo {
    /// Returns the verified daemon identity where this session was observed.
    #[must_use]
    pub const fn identity(&self) -> &ServerIdentity {
        return &self.origin.identity;
    }

    /// Returns a [`Session`] handle bound to this session's ID on the given server.
    ///
    /// # Errors
    ///
    /// Returns an error if the endpoint, bound identity, or control generation differs.
    pub fn handle(&self, server: Server) -> Result<Session> {
        return Ok(Session::from_handle(
            self.origin.handle(server)?,
            self.id.clone(),
        ));
    }
}

/// Point-in-time snapshot of a tmux window's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub(crate) origin: ObservationOrigin,
    /// Canonical window ID (e.g. `"@0"`).
    pub id: WindowId,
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
    pub raw: HashMap<String, Vec<u8>>,
}

impl WindowInfo {
    /// Returns the verified daemon identity where this window was observed.
    #[must_use]
    pub const fn identity(&self) -> &ServerIdentity {
        return &self.origin.identity;
    }

    /// Returns a [`Window`] handle bound to this window's ID on the given server.
    ///
    /// # Errors
    ///
    /// Returns an error if the endpoint, bound identity, or control generation differs.
    pub fn handle(&self, server: Server) -> Result<Window> {
        return Ok(Window::from_handle(
            self.origin.handle(server)?,
            self.id.clone(),
        ));
    }
}

/// Metadata for a window linked into a specific session slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowLinkInfo {
    pub(crate) origin: ObservationOrigin,
    /// Parent session ID containing this link.
    pub session_id: SessionId,
    /// Linked window ID.
    pub window_id: WindowId,
    /// Window name at this slot.
    pub window_name: String,
    /// Slot index within the session.
    pub index: usize,
    /// Whether this is the active window in the session.
    pub active: bool,
    /// Tmux status flags for this window (e.g. `"*"`).
    pub flags: String,
    /// Raw unparsed extra fields requested via query options.
    pub raw: HashMap<String, Vec<u8>>,
}

impl WindowLinkInfo {
    /// Returns the verified daemon identity where this link was observed.
    #[must_use]
    pub const fn identity(&self) -> &ServerIdentity {
        return &self.origin.identity;
    }

    /// Returns a [`WindowLink`] handle for this slot.
    ///
    /// # Errors
    ///
    /// Returns an error if the endpoint, bound identity, or control generation differs.
    pub fn handle(&self, server: Server) -> Result<WindowLink> {
        return Ok(WindowLink::from_handle(
            self.origin.handle(server)?,
            self.session_id.clone(),
            self.window_id.clone(),
            self.index,
        ));
    }
}

/// Point-in-time snapshot of a tmux pane's metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneInfo {
    pub(crate) origin: ObservationOrigin,
    /// Canonical pane ID (e.g. `"%0"`).
    pub id: PaneId,
    /// Window ID containing this pane.
    pub window_id: WindowId,
    /// Parent session ID if reported.
    pub session_id: Option<SessionId>,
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
    pub current_path: PathBuf,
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
    pub raw: HashMap<String, Vec<u8>>,
}

impl PaneInfo {
    /// Returns the verified daemon identity where this pane was observed.
    #[must_use]
    pub const fn identity(&self) -> &ServerIdentity {
        return &self.origin.identity;
    }

    /// Returns a [`Pane`] handle bound to this pane's ID on the given server.
    ///
    /// # Errors
    ///
    /// Returns an error if the endpoint, bound identity, or control generation differs.
    pub fn handle(&self, server: Server) -> Result<Pane> {
        return Ok(Pane::from_handle(
            self.origin.handle(server)?,
            self.id.clone(),
        ));
    }
}

/// Point-in-time snapshot of an attached tmux client terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    pub(crate) origin: ObservationOrigin,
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
    pub session_id: Option<SessionId>,
    /// Whether running in control mode (`-C`).
    pub control: bool,
    /// Whether in read-only mode (`-r`).
    pub read_only: bool,
    /// Client status flags (`#{client_flags}`).
    pub flags: Vec<String>,
    /// Raw unparsed extra fields requested via query options.
    pub raw: HashMap<String, Vec<u8>>,
}

impl ClientInfo {
    /// Returns the verified daemon identity where this client was observed.
    #[must_use]
    pub const fn identity(&self) -> &ServerIdentity {
        return &self.origin.identity;
    }

    /// Returns a [`Client`] handle bound to this client's name on the given server.
    ///
    /// # Errors
    ///
    /// Returns an error if provenance differs or the observation has no client PID.
    pub fn handle(&self, server: Server) -> Result<Client> {
        let handle = self.origin.handle(server)?;
        let pid = self
            .pid
            .ok_or_else(|| return Error::Protocol("client missing pid".to_string()))?;
        let check = ClientCheck {
            name: self.name.clone(),
            pid,
            created: self.created,
        };
        let handle = handle.with_client(check);
        return Ok(Client::from_handle(handle, self.name.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Socket;

    #[test]
    fn test_selection_info_coordinates() {
        let default_sel = SelectionInfo::default();
        assert_eq!(default_sel.start_x, 0);
        assert_eq!(default_sel.start_y, 0);
        assert_eq!(default_sel.end_x, 0);
        assert_eq!(default_sel.end_y, 0);
        assert!(!default_sel.rectangle);
        assert_eq!(default_sel.scroll_position, 0);

        let custom_sel = SelectionInfo {
            start_x: 5,
            start_y: 10,
            end_x: 25,
            end_y: 12,
            rectangle: true,
            scroll_position: 100,
        };
        assert_eq!(custom_sel.start_x, 5);
        assert_eq!(custom_sel.start_y, 10);
        assert_eq!(custom_sel.end_x, 25);
        assert_eq!(custom_sel.end_y, 12);
        assert!(custom_sel.rectangle);
        assert_eq!(custom_sel.scroll_position, 100);
    }

    #[test]
    fn test_typed_records_construction_and_raw_ownership() {
        let mut raw = HashMap::new();
        raw.insert("custom_field".to_string(), b"custom_val".to_vec());

        let origin = ObservationOrigin {
            identity: ServerIdentity {
                pid: 123,
                start_time: 1000,
                socket_path: PathBuf::from("/socket"),
                version: "3.7".to_string(),
            },
            endpoint: Endpoint {
                socket: Some(Socket::Path(PathBuf::from("/socket"))),
                temp_dir: PathBuf::from("/tmp"),
                uid: 1000,
            },
            generation: None,
        };

        let session = SessionInfo {
            origin: origin.clone(),
            id: SessionId::new("$1").unwrap(),
            name: "test-session".to_string(),
            path: PathBuf::from("/home/user"),
            created: 1000,
            activity: 2000,
            attached: 1,
            window_count: 2,
            group: None,
            raw: raw.clone(),
        };
        assert_eq!(session.id.as_str(), "$1");
        assert_eq!(session.name, "test-session");
        assert_eq!(&session.raw["custom_field"], b"custom_val");

        let window = WindowInfo {
            origin: origin.clone(),
            id: WindowId::new("@1").unwrap(),
            name: "main".to_string(),
            width: 80,
            height: 24,
            pane_count: 1,
            layout: Layout::default(),
            zoomed: false,
            raw: raw.clone(),
        };
        assert_eq!(window.id.as_str(), "@1");
        assert_eq!(window.name, "main");
        assert_eq!(window.pane_count, 1);

        let pane = PaneInfo {
            origin: origin.clone(),
            id: PaneId::new("%0").unwrap(),
            window_id: WindowId::new("@1").unwrap(),
            session_id: Some(SessionId::new("$1").unwrap()),
            session_name: Some("test-session".to_string()),
            window_name: Some("test-window".to_string()),
            window_index: Some(0),
            index: 0,
            title: "my-title".to_string(),
            current_path: PathBuf::from("/home/user"),
            current_command: "zsh".to_string(),
            pid: Some(1234),
            tty: "/dev/pts/1".to_string(),
            width: 80,
            height: 24,
            left: 0,
            top: 0,
            active: true,
            history_size: 100,
            alternate: false,
            dead: false,
            dead_status: None,
            cursor_x: 0,
            cursor_y: 0,
            mode: None,
            selection: None,
            raw: raw.clone(),
        };
        assert_eq!(pane.id.as_str(), "%0");
        assert_eq!(pane.window_id.as_str(), "@1");
        assert_eq!(pane.width, 80);
        assert_eq!(pane.height, 24);

        let link = WindowLinkInfo {
            origin: origin.clone(),
            session_id: SessionId::new("$1").unwrap(),
            window_id: WindowId::new("@1").unwrap(),
            window_name: "test-win".to_string(),
            index: 0,
            active: true,
            flags: "*".to_string(),
            raw: raw.clone(),
        };
        assert_eq!(link.session_id.as_str(), "$1");
        assert_eq!(link.window_id.as_str(), "@1");
        assert_eq!(link.index, 0);
        assert!(link.active);

        let client = ClientInfo {
            origin,
            name: ClientName::new("/dev/pts/1").unwrap(),
            tty: "/dev/pts/1".to_string(),
            pid: Some(1234),
            created: 1000,
            activity: 2000,
            width: 80,
            height: 24,
            session_id: Some(SessionId::new("$1").unwrap()),
            control: false,
            read_only: false,
            flags: vec!["read-only".to_string()],
            raw: raw.clone(),
        };
        assert_eq!(client.name.as_str(), "/dev/pts/1");
        assert!(!client.control);
        assert_eq!(client.flags, vec!["read-only".to_string()]);
    }
}
