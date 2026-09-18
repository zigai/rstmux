//! Session handle operations and lifecycle management.
use std::collections::HashMap;

use crate::command::{Command, RunOptions};
use crate::config::StartPolicy;
use crate::create::{NewWindowOptions, build_program_args};
use crate::environment::EnvironmentScope;
use crate::error::{Error, ObjectKind, Result};
use crate::handles::inner::Handle;
use crate::handles::{SessionID, WindowID, WindowLink};
use crate::hooks::HookScope;
use crate::options::SessionOptions;
use crate::records::{PaneInfo, WindowLinkInfo};
use crate::server::{Server, ServerIdentity};
use crate::wire::{literal_format, parse_records, record_format, valid_string};

/// An opaque handle to a tmux session bound to a verified daemon identity.
#[derive(Debug, Clone)]
pub struct Session {
    handle: Handle,
    id: SessionID,
}

impl Session {
    /// Constructs a session handle from a canonical session ID and server.
    #[must_use]
    pub fn from_id(server: Server, id: SessionID) -> Self {
        let origin = server.probe().map_or(
            ServerIdentity {
                pid: 0,
                start_time: 0,
                socket_path: String::new(),
                version: String::new(),
            },
            |info| return info.identity,
        );
        return Self {
            handle: Handle::new(server, origin, id.as_str(), ObjectKind::Session),
            id,
        };
    }

    /// Returns the session's canonical identifier (e.g. `"$0"`).
    #[must_use]
    pub fn id(&self) -> &SessionID {
        return &self.id;
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub fn server(&self) -> &Server {
        return self.handle.server();
    }

    /// Queries the current human-readable session name (`#{session_name}`).
    pub fn name(&self) -> Result<String> {
        let res = self.handle.act(
            "display-message",
            &["-p", "-t", self.id.as_str(), "#{session_name}"],
        )?;
        return Ok(res.stdout_string()?.trim().to_string());
    }

    /// Renames the session via `rename-session`.
    pub fn rename(&self, new_name: &str) -> Result<()> {
        if !valid_string(new_name) || new_name.is_empty() || new_name.contains([':', '.', '\\']) {
            return Err(Error::InvalidArgument(format!(
                "invalid session name: {new_name:?}"
            )));
        }

        self.handle.act(
            "rename-session",
            &["-t", self.id.as_str(), "--", &literal_format(new_name)],
        )?;
        return Ok(());
    }

    /// Destroys this session and all its unshared windows via `kill-session`.
    pub fn kill(&self) -> Result<()> {
        self.handle.act("kill-session", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Selects the previously active window in this session via `last-window`.
    pub fn last_window(&self) -> Result<()> {
        self.handle.act("last-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to the next window in this session via `next-window`.
    pub fn next_window(&self) -> Result<()> {
        self.handle.act("next-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Moves focus to the previous window in this session via `previous-window`.
    pub fn previous_window(&self) -> Result<()> {
        self.handle
            .act("previous-window", &["-t", self.id.as_str()])?;
        return Ok(());
    }

    /// Creates a new window in this session via `new-window`.
    pub fn new_window(&self, opts: NewWindowOptions) -> Result<WindowLink> {
        let mut args = vec![
            "-t".to_string(),
            self.id.as_str().to_string(),
            "-P".to_string(),
            "-F".to_string(),
            "#{window_id}:#{window_index}".to_string(),
        ];

        if let Some(name) = &opts.name {
            if !valid_string(name) {
                return Err(Error::InvalidArgument("invalid window name".to_string()));
            }
            args.push("-n".to_string());
            args.push(literal_format(name));
        }

        if let Some(idx) = opts.index {
            args.push("-t".to_string());
            args.push(format!("{}:{idx}", self.id.as_str()));
        } else if opts.before {
            args.push("-b".to_string());
        } else if opts.after {
            args.push("-a".to_string());
        }

        if opts.select {
            // new-window selects by default unless -d is passed
        } else {
            args.push("-d".to_string());
        }

        let prog_args = build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;
        args.extend(prog_args);

        let res = self.handle.act("new-window", &args)?;
        let out = res.stdout_string()?;
        let trimmed = out.trim();
        let (w_id_str, idx_str) = trimmed.split_once(':').ok_or_else(|| {
            return Error::Protocol("unexpected output from new-window -P".to_string());
        })?;

        let win_id = WindowID::new(w_id_str)?;
        let win_idx = idx_str.parse::<usize>().map_err(|_| {
            return Error::Protocol(format!(
                "invalid window index in new-window output: {idx_str}"
            ));
        })?;

        return Ok(WindowLink::new(
            self.handle.server().clone(),
            self.id.clone(),
            win_id,
            win_idx,
        ));
    }

    /// Lists all windows linked into this session via `list-windows`.
    pub fn windows(&self) -> Result<Vec<WindowLinkInfo>> {
        let server = self.handle.server();
        let fields = [
            "session_id",
            "window_id",
            "window_name",
            "window_index",
            "window_active",
            "window_flags",
        ];
        let fmt = record_format(&fields);
        let cmd = Command::new("list-windows", &["-t", self.id.as_str(), "-F", &fmt])?;
        let res = server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Ok(Vec::new());
        }

        let rows = parse_records(&res.stdout, fields.len())?;
        let mut out = Vec::with_capacity(rows.len());

        for row in rows {
            let sess_id = match row.first() {
                Some(s) => SessionID::new(s)?,
                None => continue,
            };
            let win_id = match row.get(1) {
                Some(w) => WindowID::new(w)?,
                None => continue,
            };
            let win_name = row.get(2).cloned().unwrap_or_default();
            let win_idx = row
                .get(3)
                .and_then(|s| return s.parse::<usize>().ok())
                .unwrap_or(0);
            let active = row.get(4).is_some_and(|s| return s == "1");
            let flags = row.get(5).cloned().unwrap_or_default();

            out.push(WindowLinkInfo {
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
    pub fn panes(&self) -> Result<Vec<PaneInfo>> {
        return self.server().panes_in_session(&self.id);
    }

    /// Returns an accessor for session-scoped configuration options.
    #[must_use]
    pub fn options(&self) -> SessionOptions {
        return SessionOptions::session(self.handle.server().clone(), self.id.as_str().to_string());
    }

    /// Returns an accessor for session-scoped environment variables.
    #[must_use]
    pub fn environment(&self) -> EnvironmentScope {
        return EnvironmentScope::session(
            self.handle.server().clone(),
            self.id.as_str().to_string(),
        );
    }

    /// Returns an accessor for session-scoped hooks.
    #[must_use]
    pub fn hooks(&self) -> HookScope {
        return HookScope::session(self.handle.server().clone(), self.id.as_str().to_string());
    }
}
