//! Window handle operations and layout management.

use crate::create::{RespawnOptions, SplitOptions, build_program_args};
use crate::error::{Error, Result};
use crate::handles::inner::Handle;
use crate::handles::{Pane, PaneId, Session, SessionId, WindowId, WindowLink};
use crate::hooks::HookScope;
use crate::layout::Layout;
use crate::options::WindowOptions;
use crate::records::PaneInfo;
use crate::server::Server;
use crate::wire::{literal_format, valid_string};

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
    pub fn from_id(server: Server, id: WindowId) -> Result<Self> {
        let info = server.probe()?;
        return Ok(Self {
            handle: Handle::new(server, info.identity, id.as_str()),
            id,
        });
    }

    /// Returns the window's canonical identifier (e.g. `"@0"`).
    #[must_use]
    pub fn id(&self) -> &WindowId {
        return &self.id;
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub fn server(&self) -> &Server {
        return self.handle.server();
    }

    /// Queries the current human-readable window name (`#{window_name}`).
    pub fn name(&self) -> Result<String> {
        let res = self.handle.act(
            "display-message",
            &["-p", "-t", self.id.as_str(), "#{window_name}"],
        )?;
        return Ok(res.stdout_string()?.trim().to_string());
    }

    /// Renames the window via `rename-window`.
    pub fn rename(&self, new_name: &str) -> Result<()> {
        if !valid_string(new_name) || new_name.is_empty() {
            return Err(Error::InvalidArgument(format!(
                "invalid window name: {new_name:?}"
            )));
        }

        self.handle.act(
            "rename-window",
            &["-t", self.id.as_str(), "--", &literal_format(new_name)],
        )?;
        return Ok(());
    }
    /// Destroys this window across all sessions where it is linked via `kill-window`.
    pub fn kill(&self) -> Result<()> {
        self.handle.act("kill-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Selects the previously active pane in this window via `last-pane`.
    pub fn last_pane(&self) -> Result<()> {
        self.handle.act("last-pane", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Cycles to the next layout algorithm via `next-layout`.
    pub fn next_layout(&self) -> Result<()> {
        self.handle.act("next-layout", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Cycles to the previous layout algorithm via `previous-layout`.
    pub fn previous_layout(&self) -> Result<()> {
        self.handle
            .act("previous-layout", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Applies a specific layout algorithm or geometry via `select-layout`.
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
    pub fn resize(&self, width: Option<usize>, height: Option<usize>) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if let Some(w) = width {
            args.push("-x".to_string());
            args.push(w.to_string());
        }
        if let Some(h) = height {
            args.push("-y".to_string());
            args.push(h.to_string());
        }

        self.handle.act("resize-window", &args)?;
        return Ok(());
    }

    /// Respawns the window process via `respawn-window`.
    pub fn respawn(&self, opts: RespawnOptions) -> Result<()> {
        let mut args = vec!["-t".to_string(), self.id.as_str().to_string()];
        if opts.kill {
            args.push("-k".to_string());
        }

        let prog_args = build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;
        args.extend(prog_args);

        self.handle.act("respawn-window", &args)?;
        return Ok(());
    }

    /// Links this window into an additional session slot via `link-window`.
    pub fn link(
        &self,
        target_session: &SessionId,
        index: Option<usize>,
        select: bool,
    ) -> Result<WindowLink> {
        let dst_target = index.map_or_else(
            || return target_session.as_str().to_string(),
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

        self.handle.act("link-window", &args)?;

        let slot_idx = index.unwrap_or_else(|| {
            let sess = Session::from_id(self.server().clone(), target_session.clone()).ok();
            return sess
                .and_then(|s| return s.windows().ok())
                .and_then(|wins| {
                    return wins
                        .iter()
                        .find(|w| return w.window_id == self.id)
                        .map(|w| return w.index);
                })
                .unwrap_or(0);
        });

        return WindowLink::new(
            self.handle.server().clone(),
            target_session.clone(),
            self.id.clone(),
            slot_idx,
        );
    }

    /// Lists all panes inside this window via `list-panes`.
    pub fn panes(&self) -> Result<Vec<PaneInfo>> {
        return self.server().panes_in_window(&self.id);
    }

    /// Queries the currently focused pane in this window.
    pub fn active_pane(&self) -> Result<Pane> {
        let res = self.handle.act(
            "display-message",
            &["-p", "-t", self.id.as_str(), "#{pane_id}"],
        )?;
        let pane_id_str = res.stdout_string()?.trim().to_string();
        let pane_id = PaneId::new(pane_id_str)?;
        return Pane::from_id(self.server().clone(), pane_id);
    }

    /// Splits the currently active pane in this window.
    pub fn split(&self, opts: SplitOptions) -> Result<Pane> {
        let pane = self.active_pane()?;
        return pane.split(opts);
    }

    /// Returns an accessor for window-scoped configuration options.
    #[must_use]
    pub fn options(&self) -> WindowOptions {
        return WindowOptions::window(self.handle.server().clone(), self.id.as_str().to_string());
    }

    /// Returns an accessor for window-scoped hooks.
    #[must_use]
    pub fn hooks(&self) -> HookScope {
        return HookScope::window(self.handle.server().clone(), self.id.clone());
    }
}
