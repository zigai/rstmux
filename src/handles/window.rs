//! Window handle operations and layout management.

use crate::batch::{rename_args, resize_args};
use crate::command::{Command, CommandSequence};
use crate::create::{RespawnOptions, SplitOptions, build_program_args};
use crate::error::{Error, ObjectKind, Result};
use crate::guard::GuardSet;
use crate::handles::inner::Handle;
use crate::handles::window_link::{link_query, parse_link_index};
use crate::handles::{Pane, PaneId, SessionId, WindowId, WindowLink};
use crate::hooks::HookScope;
use crate::layout::Layout;
use crate::options::WindowOptions;
use crate::query::QueryOptions;
use crate::query::list_panes;
use crate::records::{ObservationOrigin, PaneInfo, WindowInfo, WindowLinkInfo};
use crate::server::{Server, ServerIdentity};
use crate::wire::valid_string;

/// An opaque handle to a shared tmux window object.
///
/// Killing a Window terminates it across all sessions where it is linked.
#[derive(Debug, Clone)]
pub struct Window {
    handle: Handle,
    id: WindowId,
}

impl Window {
    /// Constructs a window handle from a canonical window ID and server.
    ///
    /// # Errors
    ///
    /// Returns an error if the server identity cannot be probed or its response is malformed.
    pub fn from_id(server: Server, id: WindowId) -> Result<Self> {
        return Ok(Self::from_handle(Handle::probe(server)?, id));
    }

    /// Wraps an already verified handle for another object on the same daemon.
    pub(crate) const fn from_handle(handle: Handle, id: WindowId) -> Self {
        return Self { handle, id };
    }

    pub(crate) fn batch_guards(&self, server: &Server) -> Result<GuardSet> {
        if !self.handle.same_origin(server) {
            return Err(Error::ServerChanged);
        }
        return Ok(self.handle.guards());
    }

    pub(crate) fn observed_identity(&self) -> &ServerIdentity {
        return self.handle.origin();
    }

    pub(crate) fn same_origin(&self, server: &Server, identity: &ServerIdentity) -> bool {
        return self.handle.origin() == identity
            && self.handle.server().endpoint() == server.endpoint()
            && self
                .handle
                .server()
                .observation_generation()
                .is_none_or(|generation| {
                    return server.observation_generation() == Some(generation);
                });
    }

    /// Returns the window's canonical identifier (e.g. `"@0"`).
    #[must_use]
    pub fn id(&self) -> &WindowId {
        return &self.id;
    }

    /// Evaluates an explicit tmux format expression in this window's context.
    ///
    /// # Errors
    ///
    /// Returns an error if the expression contains NUL, the window is unavailable, or tmux cannot evaluate it.
    pub fn format(&self, expr: &str) -> Result<Vec<u8>> {
        return self
            .handle
            .format(self.id.as_str(), ObjectKind::Window, expr);
    }

    /// Evaluates multiple explicit tmux format expressions in this window's context.
    ///
    /// # Errors
    ///
    /// Returns an error if an expression contains NUL, tmux fails, or the returned field count is inconsistent.
    pub fn format_multi(&self, exprs: &[&str]) -> Result<Vec<Vec<u8>>> {
        return self
            .handle
            .format_multi(self.id.as_str(), ObjectKind::Window, exprs);
    }

    /// Queries the server for current point-in-time metadata of this window.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is missing, the server query fails, or the response is malformed.
    pub fn info(&self) -> Result<WindowInfo> {
        return self.info_with(&QueryOptions::default());
    }

    /// Queries the server for metadata of this window with custom query options.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is absent, the bound daemon changed,
    /// the query options are invalid, or tmux returns malformed records.
    pub fn info_with(&self, opts: &QueryOptions) -> Result<WindowInfo> {
        let mut query_opts = opts.clone();
        query_opts.filter = Some(format!("#{{==:#{{window_id}},{}}}", self.id.as_str()));
        let windows = self.handle.bound_server().windows_with(&query_opts)?;
        return windows
            .into_iter()
            .next()
            .ok_or_else(|| return Error::NotFound(self.id.as_str().to_string()));
    }

    /// Lists the session slots that refer to this window.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon changed, the list command fails,
    /// or the response is malformed.
    pub fn links(&self) -> Result<Vec<WindowLinkInfo>> {
        let options = QueryOptions {
            filter: Some(format!("#{{==:#{{window_id}},{}}}", self.id.as_str())),
            extra_fields: Vec::new(),
        };
        return self
            .handle
            .bound_server()
            .windows_and_links_with(&options)
            .map(|(_, links)| return links);
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub fn server(&self) -> &Server {
        return self.handle.server();
    }

    /// Queries the current human-readable window name (`#{window_name}`).
    ///
    /// # Errors
    ///
    /// Returns an error if the window is missing, tmux fails, or the name is not valid UTF-8.
    pub fn name(&self) -> Result<String> {
        let res = self.handle.read(
            "display-message",
            &["-p", "-t", self.id.as_str(), "#{window_name}"],
        )?;
        return Ok(res.stdout_string()?.trim().to_string());
    }

    /// Renames the window via `rename-window`.
    ///
    /// # Errors
    ///
    /// Returns an error if the name would be normalized by tmux,
    /// the bound window changed, or tmux rejects the rename.
    pub fn rename(&self, new_name: &str) -> Result<()> {
        let args = rename_args(self.id.as_str(), new_name, true)?;
        self.handle.act("rename-window", &args)?;
        return Ok(());
    }

    /// Destroys this window across all sessions where it is linked via `kill-window`.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is stale or tmux refuses to destroy it.
    pub fn kill(&self) -> Result<()> {
        self.handle.act("kill-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Selects the previously active pane in this window via `last-pane`.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is stale or tmux cannot select its previous pane.
    pub fn last_pane(&self) -> Result<()> {
        self.handle.act("last-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Cycles to the next layout algorithm via `next-layout`.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is stale or tmux refuses the layout change.
    pub fn next_layout(&self) -> Result<()> {
        self.handle.act("next-layout", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Cycles to the previous layout algorithm via `previous-layout`.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is stale or tmux refuses the layout change.
    pub fn previous_layout(&self) -> Result<()> {
        self.handle
            .act("previous-layout", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Applies a specific layout algorithm or geometry via `select-layout`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for an empty or NUL-containing layout, or a tmux error if applying it fails.
    pub fn select_layout(&self, layout: &Layout) -> Result<()> {
        let s = layout.as_str();
        if !valid_string(s) || s.is_empty() {
            return Err(Error::InvalidArgument("invalid layout".to_string()));
        }

        self.handle
            .act("select-layout", &["-t", self.id.as_str(), s])?;
        return Ok(());
    }

    /// Resizes the window to explicit cell dimensions via `resize-window`.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is stale or tmux rejects the requested dimensions.
    pub fn resize(&self, width: Option<usize>, height: Option<usize>) -> Result<()> {
        let args = resize_args(self.id.as_str(), width, height)?;
        self.handle.act("resize-window", &args)?;
        return Ok(());
    }

    /// Respawns the window process via `respawn-window`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid program settings, a stale window, or a failed tmux respawn.
    pub fn respawn(&self, opts: RespawnOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if opts.kill {
            args.push("-k".to_string());
        }

        let dir = self.server().resolve_optional_path(opts.dir.as_deref());
        let prog_args = build_program_args(
            dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;
        self.handle
            .act_values("respawn-window", &args, prog_args, None, false)?;
        return Ok(());
    }

    /// Links this window into an additional session slot via `link-window`.
    ///
    /// # Errors
    ///
    /// Returns an error if the target session is missing, the destination slot is occupied, or tmux rejects the link.
    pub fn link(
        &self,
        target_session: &SessionId,
        index: Option<usize>,
        select: bool,
    ) -> Result<WindowLink> {
        let dst_target = index.map_or_else(
            || return format!("{}:", target_session.as_str()),
            |idx| return format!("{}:{idx}", target_session.as_str()),
        );

        let mut args = vec![
            "-s".to_string(),
            self.id.as_str().to_string(),
            "-t".to_string(),
            dst_target,
        ];
        if !select {
            args.push("-d".to_string());
        }

        // link-window has no -P; report the new slot in the same invocation.
        let seq = CommandSequence::new(vec![
            Command::with_args("link-window", &args)?,
            link_query(target_session, &self.id)?,
        ]);
        let res = self.handle.act_sequence(&seq)?;
        let slot_idx = parse_link_index(&res.stdout, index)?;

        return Ok(WindowLink::from_handle(
            self.handle.sibling(),
            target_session.clone(),
            self.id.clone(),
            slot_idx,
        ));
    }

    /// Lists all panes inside this window via `list-panes`.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is unavailable, tmux fails, or pane records are malformed.
    pub fn panes(&self) -> Result<Vec<PaneInfo>> {
        let args = vec!["-t".to_string(), self.id.to_string()];
        let origin = ObservationOrigin {
            identity: self.handle.origin().clone(),
            endpoint: self.handle.server().endpoint().clone(),
            generation: self.handle.server().observation_generation(),
        };
        return list_panes(&origin, args, &[], |cmd| {
            return self
                .handle
                .read_sequence(&CommandSequence::new(vec![cmd.clone()]));
        });
    }

    /// Queries the currently focused pane in this window.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is unavailable, tmux fails, or its active pane ID is invalid.
    pub fn active_pane(&self) -> Result<Pane> {
        let res = self.handle.read(
            "display-message",
            &["-p", "-t", self.id.as_str(), "#{pane_id}"],
        )?;
        let pane_id_str = res.stdout_string()?.trim().to_string();
        let pane_id = PaneId::new(pane_id_str)?;
        return Ok(Pane::from_handle(self.handle.sibling(), pane_id));
    }

    /// Splits the currently active pane in this window.
    ///
    /// # Errors
    ///
    /// Returns an error if the active pane cannot be found or the requested split fails.
    pub fn split(&self, opts: SplitOptions) -> Result<Pane> {
        opts.validate()?;

        let pane = self.active_pane()?;
        return pane.split(opts);
    }

    /// Returns an accessor for window-scoped configuration options.
    #[must_use]
    pub fn options(&self) -> WindowOptions {
        return WindowOptions::window(self.handle.bound_server(), self.id.as_str().to_string());
    }

    /// Returns an accessor for window-scoped hooks.
    #[must_use]
    pub fn hooks(&self) -> HookScope {
        return HookScope::window(self.handle.bound_server(), self.id.clone());
    }
}
