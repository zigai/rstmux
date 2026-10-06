//! Session window link membership operations (`WindowLink`).

use crate::command::Command;
use crate::command::CommandSequence;
use crate::error::{Error, ObjectKind, Result};
use crate::guard::LinkCheck;
use crate::handles::inner::Handle;
use crate::handles::{Session, SessionId, Window, WindowId};
use crate::query::QueryOptions;
use crate::records::WindowLinkInfo;
use crate::server::Server;
use crate::wire::{parse_field, parse_records, record_format};

/// Represents a window linked into a specific session slot index.
///
/// In tmux, a single Window may be linked into multiple sessions simultaneously at different indices.
#[derive(Debug, Clone)]
pub struct WindowLink {
    handle: Handle,
    session_id: SessionId,
    window_id: WindowId,
    index: usize,
}

impl WindowLink {
    /// Constructs a new [`WindowLink`].
    ///
    /// # Errors
    ///
    /// Fails if probing the daemon fails (including when no server is listening).
    pub fn new(
        server: Server,
        session_id: SessionId,
        window_id: WindowId,
        index: usize,
    ) -> Result<Self> {
        return Ok(Self::from_handle(
            Handle::probe(server)?,
            session_id,
            window_id,
            index,
        ));
    }

    /// Wraps a handle on a verified daemon, adding the slot check for this link.
    pub(crate) fn from_handle(
        handle: Handle,
        session_id: SessionId,
        window_id: WindowId,
        index: usize,
    ) -> Self {
        let handle = handle.with_link(LinkCheck {
            session_id: session_id.clone(),
            window_id: window_id.clone(),
            index,
        });
        return Self {
            handle,
            session_id,
            window_id,
            index,
        };
    }

    /// Returns the session ID containing this link.
    #[must_use]
    pub fn session_id(&self) -> &SessionId {
        return &self.session_id;
    }

    /// Returns the linked window ID.
    #[must_use]
    pub fn window_id(&self) -> &WindowId {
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

    /// Evaluates an explicit tmux format expression in this window link's context.
    ///
    /// # Errors
    ///
    /// Fails for a NUL-containing expression, a changed window link or daemon, a failed tmux
    /// query, or malformed format output.
    pub fn format(&self, expr: &str) -> Result<Vec<u8>> {
        return self
            .handle
            .format(&self.target(), ObjectKind::WindowLink, expr);
    }

    /// Evaluates multiple explicit tmux format expressions in this window link's context.
    ///
    /// # Errors
    ///
    /// Fails for a NUL-containing expression, a changed window link or daemon, a failed tmux
    /// query, or malformed format output.
    pub fn format_multi(&self, exprs: &[&str]) -> Result<Vec<Vec<u8>>> {
        return self
            .handle
            .format_multi(&self.target(), ObjectKind::WindowLink, exprs);
    }

    /// Queries the server for current point-in-time metadata of this window link slot.
    ///
    /// # Errors
    ///
    /// Fails if the link is absent, the session or daemon changed, or listing its windows fails
    /// or returns malformed records.
    pub fn info(&self) -> Result<WindowLinkInfo> {
        return self.info_with(&QueryOptions::default());
    }

    /// Queries the server for metadata of this window link slot with custom query options.
    ///
    /// # Errors
    ///
    /// Fails if the link is absent, the session or daemon changed, or listing its windows fails
    /// or returns malformed records.
    pub fn info_with(&self, _opts: &QueryOptions) -> Result<WindowLinkInfo> {
        let links = self.session()?.windows()?;
        return links
            .into_iter()
            .find(|l| return l.index == self.index && l.window_id == self.window_id)
            .ok_or_else(|| return Error::NotFound(self.target()));
    }

    /// Returns the underlying window handle.
    ///
    /// # Errors
    ///
    /// This method currently has no error paths; it only constructs a window handle.
    pub fn window(&self) -> Result<Window> {
        return Ok(Window::from_handle(
            self.handle.sibling(),
            self.window_id.clone(),
        ));
    }

    /// Returns the parent session handle.
    ///
    /// # Errors
    ///
    /// This method currently has no error paths; it only constructs a session handle.
    pub fn session(&self) -> Result<Session> {
        return Ok(Session::from_handle(
            self.handle.sibling(),
            self.session_id.clone(),
        ));
    }

    /// Focuses this window link in its session via `select-window`.
    ///
    /// # Errors
    ///
    /// Fails if the link or daemon changed, or tmux rejects `select-window`.
    pub fn select(&self) -> Result<()> {
        self.handle.act("select-window", &["-t", &self.target()])?;
        return Ok(());
    }

    /// Unlinks this window from the session via `unlink-window`.
    ///
    /// If `force` is true, passes `-k` to kill the window if this was its last link.
    ///
    /// # Errors
    ///
    /// Fails if the link or daemon changed, or tmux rejects `unlink-window`.
    pub fn unlink(&self, force: bool) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.target()];
        if force {
            args.push("-k".to_string());
        }

        self.handle.act("unlink-window", &args)?;
        return Ok(());
    }

    /// Moves this window to another session slot via `move-window`.
    ///
    /// # Errors
    ///
    /// Fails if the link or daemon changed, tmux rejects the move, or the destination slot
    /// query fails or is ambiguous.
    pub fn move_to(
        &self,
        dst_session: &SessionId,
        dst_index: Option<usize>,
        select: bool,
    ) -> Result<Self> {
        let dst_target = dst_index.map_or_else(
            || return format!("{}:", dst_session.as_str()),
            |idx| return format!("{}:{idx}", dst_session.as_str()),
        );

        let mut args = vec![
            "-s".to_string(),
            self.target(),
            "-t".to_string(),
            dst_target,
        ];
        if !select {
            args.push("-d".to_string());
        }

        // move-window has no -P; report the destination slot in the same invocation.
        let seq = CommandSequence::new(vec![
            Command::with_args("move-window", &args)?,
            link_query(dst_session, &self.window_id)?,
        ]);
        let res = self.handle.act_sequence(&seq)?;
        let slot_idx = parse_link_index(&res.stdout, dst_index)?;

        return Ok(Self::from_handle(
            self.handle.sibling(),
            dst_session.clone(),
            self.window_id.clone(),
            slot_idx,
        ));
    }

    /// Swaps this window with another window slot via `swap-window`.
    ///
    /// # Errors
    ///
    /// Fails if this link or its daemon changed, or tmux rejects `swap-window`.
    pub fn swap_with(&self, other: &Self) -> Result<()> {
        self.handle.act(
            "swap-window",
            &["-s", &self.target(), "-t", &other.target()],
        )?;
        return Ok(());
    }
}

/// Lists the slot indexes where `window_id` is linked in `session_id`.
pub(crate) fn link_query(session_id: &SessionId, window_id: &WindowId) -> Result<Command> {
    let filter = format!("#{{==:#{{window_id}},{}}}", window_id.as_str());
    return Command::with_args(
        "list-windows",
        &[
            "-t",
            session_id.as_str(),
            "-f",
            &filter,
            "-F",
            &record_format(&["window_index"]),
        ],
    );
}

/// Selects the slot reported by [`link_query`], preferring `wanted` when given.
///
/// A window linked into the same session more than once is ambiguous without `wanted`.
pub(crate) fn parse_link_index(stdout: &[u8], wanted: Option<usize>) -> Result<usize> {
    let indexes = parse_records(stdout, 1)?
        .into_iter()
        .map(|row| return parse_field::<usize>(row.first().map(String::as_str), "window_index"))
        .collect::<Result<Vec<_>>>()?;
    if let Some(wanted) = wanted {
        if indexes.contains(&wanted) {
            return Ok(wanted);
        }
        return Err(Error::Inconsistent(format!(
            "window not linked at requested index {wanted}"
        )));
    }
    match indexes.as_slice() {
        [index] => return Ok(*index),
        [] => return Err(Error::Inconsistent("window link not found".to_string())),
        _ => {
            return Err(Error::AmbiguousTarget(
                "window is linked more than once in the session".to_string(),
            ));
        }
    }
}
