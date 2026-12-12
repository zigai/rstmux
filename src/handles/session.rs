//! Session handle operations and lifecycle management.

use std::collections::HashMap;

use crate::batch::rename_args;
use crate::create::{NewWindowOptions, Placement, build_program_args};
use crate::environment::EnvironmentScope;
use crate::error::{Error, ObjectKind, Result};
use crate::guard::GuardSet;
use crate::handles::inner::Handle;
use crate::handles::{SessionId, WindowId, WindowLink};
use crate::hooks::HookScope;
use crate::options::SessionOptions;
use crate::query::QueryOptions;
use crate::records::{ObservationOrigin, PaneInfo, SessionInfo, WindowLinkInfo};
use crate::server::{Server, ServerIdentity};
use crate::wire::{literal_format, parse_field, parse_records, record_format, valid_window_name};

/// An opaque handle to a tmux session bound to a verified daemon identity.
#[derive(Debug, Clone)]
pub struct Session {
    handle: Handle,
    id: SessionId,
}

impl Session {
    /// Constructs a session handle from a canonical session ID and server.
    ///
    /// # Errors
    ///
    /// Fails if the daemon probe fails (including when no server is listening).
    pub fn from_id(server: Server, id: SessionId) -> Result<Self> {
        return Ok(Self::from_handle(Handle::probe(server)?, id));
    }

    /// Wraps an already verified handle for another object on the same daemon.
    pub(crate) const fn from_handle(handle: Handle, id: SessionId) -> Self {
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

    /// Returns the session's canonical identifier (e.g. `"$0"`).
    #[must_use]
    pub fn id(&self) -> &SessionId {
        return &self.id;
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub fn server(&self) -> &Server {
        return self.handle.server();
    }

    /// Queries the current human-readable session name (`#{session_name}`).
    ///
    /// # Errors
    ///
    /// Fails if the daemon changed, tmux cannot display the session name, or its output is not
    /// UTF-8.
    pub fn name(&self) -> Result<String> {
        let res = self.handle.read(
            "display-message",
            &["-p", "-t", self.id.as_str(), "#{session_name}"],
        )?;
        return Ok(res.stdout_string()?.trim().to_string());
    }

    /// Evaluates an explicit tmux format expression in this session's context.
    ///
    /// # Errors
    ///
    /// Fails for a NUL-containing expression, a changed daemon, a failed tmux query, or
    /// malformed format output.
    pub fn format(&self, expr: &str) -> Result<Vec<u8>> {
        return self
            .handle
            .format(self.id.as_str(), ObjectKind::Session, expr);
    }

    /// Evaluates multiple explicit tmux format expressions in this session's context.
    ///
    /// # Errors
    ///
    /// Fails for a NUL-containing expression, a changed daemon, a failed tmux query, or
    /// malformed format output.
    pub fn format_multi(&self, exprs: &[&str]) -> Result<Vec<Vec<u8>>> {
        return self
            .handle
            .format_multi(self.id.as_str(), ObjectKind::Session, exprs);
    }

    /// Queries the server for current point-in-time metadata of this session.
    ///
    /// # Errors
    ///
    /// Fails if the session is absent, the bound daemon changed, or tmux returns malformed
    /// session records.
    pub fn info(&self) -> Result<SessionInfo> {
        return self.info_with(&QueryOptions::default());
    }

    /// Queries the server for metadata of this session with custom query options.
    ///
    /// # Errors
    ///
    /// Returns an error if the session is absent, the bound daemon changed,
    /// the query options are invalid, or tmux returns malformed records.
    pub fn info_with(&self, opts: &QueryOptions) -> Result<SessionInfo> {
        let mut query_opts = opts.clone();
        query_opts.filter = Some(format!("#{{==:#{{session_id}},{}}}", self.id.as_str()));
        let sessions = self.handle.bound_server().sessions_with(&query_opts)?;
        return sessions
            .into_iter()
            .next()
            .ok_or_else(|| return Error::NotFound(self.id.as_str().to_string()));
    }

    /// Renames the session via `rename-session`.
    ///
    /// # Errors
    ///
    /// Fails for an invalid session name, a changed daemon, or a rejected `rename-session` command.
    pub fn rename(&self, new_name: &str) -> Result<()> {
        let args = rename_args(self.id.as_str(), new_name, false)?;
        self.handle.act("rename-session", &args)?;
        return Ok(());
    }

    /// Destroys this session and all its unshared windows via `kill-session`.
    ///
    /// # Errors
    ///
    /// Fails if the daemon changed or tmux rejects `kill-session` (for example, if the session
    /// is gone).
    pub fn kill(&self) -> Result<()> {
        self.handle.act("kill-session", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Renumbers this session's windows according to its base-index option.
    ///
    /// # Errors
    ///
    /// Returns an error if the bound daemon changed or tmux rejects the move.
    pub fn renumber_windows(&self) -> Result<()> {
        self.handle.act(
            "move-window",
            &["-r", "-t", &format!("{}:", self.id.as_str())],
        )?;
        return Ok(());
    }

    /// Selects the previously active window in this session via `last-window`.
    ///
    /// # Errors
    ///
    /// Fails if the daemon changed or tmux rejects `last-window` (for example, without a
    /// previous window).
    pub fn last_window(&self) -> Result<()> {
        self.handle.act("last-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to the next window in this session via `next-window`.
    ///
    /// # Errors
    ///
    /// Fails if the daemon changed or tmux rejects `next-window`.
    pub fn next_window(&self) -> Result<()> {
        self.handle.act("next-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to the previous window in this session via `previous-window`.
    ///
    /// # Errors
    ///
    /// Fails if the daemon changed or tmux rejects `previous-window`.
    pub fn previous_window(&self) -> Result<()> {
        self.handle
            .act("previous-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Creates a new window in this session via `new-window`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid window options, a changed daemon or session,
    /// a failed command, or a malformed new-window record.
    pub fn new_window(&self, opts: NewWindowOptions) -> Result<WindowLink> {
        let target = opts.index.map_or_else(
            || return format!("{}:", self.id.as_str()),
            |idx| return format!("{}:{idx}", self.id.as_str()),
        );
        let mut args = vec![
            "-t".to_string(),
            target,
            "-P".to_string(),
            "-F".to_string(),
            "#{window_id}:#{window_index}".to_string(),
        ];

        if let Some(name) = &opts.name {
            if !valid_window_name(name) {
                return Err(Error::InvalidArgument("invalid window name".to_string()));
            }
            args.push("-n".to_string());
            args.push(literal_format(name));
        }

        if opts.index.is_none() {
            match opts.placement {
                Some(Placement::Before) => args.push("-b".to_string()),
                Some(Placement::After) => args.push("-a".to_string()),
                None => {}
            }
        }

        if opts.select {
            // new-window selects by default unless -d is passed
        } else {
            args.push("-d".to_string());
        }

        let dir = self.server().resolve_optional_path(opts.dir.as_deref());
        let prog_args = build_program_args(
            dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;
        let res = self
            .handle
            .act_values("new-window", &args, prog_args, None, false)?;
        let out = res.stdout_string()?;
        let trimmed = out.trim();
        let (w_id_str, idx_str) = trimmed.split_once(':').ok_or_else(|| {
            return Error::Protocol("unexpected output from new-window -P".to_string());
        })?;

        let win_id = WindowId::new(w_id_str)?;
        let win_idx = idx_str.parse::<usize>().map_err(|source| {
            return Error::protocol_source(
                format!("invalid window index in new-window output: {idx_str}"),
                source,
            );
        })?;

        return Ok(WindowLink::from_handle(
            self.handle.sibling(),
            self.id.clone(),
            win_id,
            win_idx,
        ));
    }

    /// Lists all windows linked into this session via `list-windows`.
    ///
    /// # Errors
    ///
    /// Fails if the daemon or session changed, `list-windows` fails, or its records contain
    /// invalid fields.
    pub fn windows(&self) -> Result<Vec<WindowLinkInfo>> {
        let fields = [
            "session_id",
            "window_id",
            "window_name",
            "window_index",
            "window_active",
            "window_flags",
        ];
        let fmt = record_format(&fields);
        let res = self
            .handle
            .read("list-windows", &["-t", self.id.as_str(), "-F", &fmt])?;

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());
        let origin = ObservationOrigin {
            identity: self.handle.origin().clone(),
            endpoint: self.handle.server().endpoint().clone(),
            generation: self.handle.server().observation_generation(),
        };

        for row in rows {
            let sess_id = match row.first() {
                Some(s) => SessionId::new(s)?,
                None => continue,
            };
            let win_id = match row.get(1) {
                Some(w) => WindowId::new(w)?,
                None => continue,
            };
            let win_name = row.get(2).cloned().unwrap_or_default();
            let win_idx = parse_field::<usize>(row.get(3).map(String::as_str), "window_index")?;
            let active = row.get(4).is_some_and(|s| return s == "1");
            let flags = row.get(5).cloned().unwrap_or_default();

            out.push(WindowLinkInfo {
                origin: origin.clone(),
                session_id: sess_id,
                window_id: win_id,
                window_name: win_name,
                index: win_idx,
                active,
                flags,
                raw: HashMap::new(),
            });
        }

        return Ok(out);
    }

    /// Lists all panes inside this session via `list-panes -s`.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon or session changed, the list command fails,
    /// or the pane records are malformed.
    pub fn panes(&self) -> Result<Vec<PaneInfo>> {
        return self.panes_with(&QueryOptions::default());
    }

    /// Lists panes in this session matching the query options.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid fields or filters, a changed daemon,
    /// a failed list command, or malformed records.
    pub fn panes_with(&self, opts: &QueryOptions) -> Result<Vec<PaneInfo>> {
        return self
            .handle
            .bound_server()
            .panes_in_session_with(&self.id, opts);
    }

    /// Returns an accessor for session-scoped configuration options.
    #[must_use]
    pub fn options(&self) -> SessionOptions {
        return SessionOptions::session(self.handle.bound_server(), self.id.as_str().to_string());
    }

    /// Returns an accessor for session-scoped environment variables.
    #[must_use]
    pub fn environment(&self) -> EnvironmentScope {
        return EnvironmentScope::session(self.handle.bound_server(), self.id.clone());
    }

    /// Returns an accessor for session-scoped hooks.
    #[must_use]
    pub fn hooks(&self) -> HookScope {
        return HookScope::session(self.handle.bound_server(), self.id.clone());
    }
}
