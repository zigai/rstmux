//! Session window link membership operations (`WindowLink`).

use crate::error::{Error, ObjectKind, Result};
use crate::handles::inner::Handle;
use crate::handles::{Session, SessionID, Window, WindowID};
use crate::server::{Server, ServerIdentity};

/// Represents a window linked into a specific session slot index.
///
/// In tmux, a single Window may be linked into multiple sessions simultaneously at different indices.
#[derive(Debug, Clone)]
pub struct WindowLink {
    handle: Handle,
    session_id: SessionID,
    window_id: WindowID,
    index: usize,
}

impl WindowLink {
    /// Constructs a new [`WindowLink`].
    #[must_use]
    pub fn new(server: Server, session_id: SessionID, window_id: WindowID, index: usize) -> Self {
        let origin = server.probe().map_or(
            ServerIdentity {
                pid: 0,
                start_time: 0,
                socket_path: String::new(),
                version: String::new(),
            },
            |info| return info.identity,
        );
        let target = format!("{}:{index}", session_id.as_str());
        return Self {
            handle: Handle::new(server, origin, target, ObjectKind::WindowLink),
            session_id,
            window_id,
            index,
        };
    }

    /// Returns the session ID containing this link.
    #[must_use]
    pub fn session_id(&self) -> &SessionID {
        return &self.session_id;
    }

    /// Returns the linked window ID.
    #[must_use]
    pub fn window_id(&self) -> &WindowID {
        return &self.window_id;
    }

    /// Returns the slot index in the session.
    #[must_use]
    pub const fn index(&self) -> usize {
        return self.index;
    }

    /// Returns the target string in `session:index` syntax.
    #[must_use]
    pub fn target(&self) -> String {
        return format!("{}:{}", self.session_id.as_str(), self.index);
    }

    /// Returns the underlying window handle.
    #[must_use]
    pub fn window(&self) -> Window {
        return Window::from_id(self.handle.server().clone(), self.window_id.clone());
    }

    /// Returns the parent session handle.
    #[must_use]
    pub fn session(&self) -> Session {
        return Session::from_id(self.handle.server().clone(), self.session_id.clone());
    }

    /// Focuses this window link in its session via `select-window`.
    pub fn select(&self) -> Result<()> {
        self.handle.act("select-window", &["-t", &self.target()])?;
        return Ok(());
    }

    /// Unlinks this window from the session via `unlink-window`.
    ///
    /// If `force` is true, passes `-k` to kill the window if this was its last link.
    pub fn unlink(&self, force: bool) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.target()];
        if force {
            args.push("-k".to_string());
        }

        self.handle.act("unlink-window", &args)?;
        return Ok(());
    }

    /// Moves this window to another session slot via `move-window`.
    pub fn move_to(
        &self,
        dst_session: &SessionID,
        dst_index: Option<usize>,
        select: bool,
    ) -> Result<Self> {
        let dst_target = dst_index.map_or_else(
            || return dst_session.as_str().to_string(),
            |idx| return format!("{}:{idx}", dst_session.as_str()),
        );

        let mut args = vec![
            "-s".to_string(),
            self.target(),
            "-t".to_string(),
            dst_target,
            "-P".to_string(),
            "-F".to_string(),
            "#{window_index}".to_string(),
        ];
        if !select {
            args.push("-d".to_string());
        }

        let res = self.handle.act("move-window", &args)?;
        let out = res.stdout_string()?;
        let slot_idx = out.trim().parse::<usize>().map_err(|_| {
            return Error::Protocol(format!("invalid index in move-window output: {out}"));
        })?;

        return Ok(Self::new(
            self.handle.server().clone(),
            dst_session.clone(),
            self.window_id.clone(),
            slot_idx,
        ));
    }

    /// Swaps this window with another window slot via `swap-window`.
    pub fn swap_with(&self, other: &Self) -> Result<()> {
        self.handle.act(
            "swap-window",
            &["-s", &self.target(), "-t", &other.target()],
        )?;
        return Ok(());
    }
}
