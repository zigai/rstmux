//! Scoped tmux hooks and key bindings management.

use crate::command::{Command, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::handles::{PaneId, SessionId, WindowId};
use crate::input::Key;
use crate::server::Server;
use crate::wire::valid_string;

/// A single hook entry returned by listing hooks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEntry {
    /// Hook event name (e.g. "client-attached", "pane-died").
    pub name: String,
    /// Command sequence bound to this hook.
    pub command: String,
}

/// Scope target for tmux hooks (`set-hook` / `show-hooks`).
#[derive(Debug, Clone)]
pub struct HookScope {
    server: Server,
    flag: Option<&'static str>,
    target_id: Option<String>,
}

impl HookScope {
    /// Global hook scope (`-g` flag).
    #[must_use]
    pub const fn global(server: Server) -> Self {
        return Self {
            server,
            flag: Some("-g"),
            target_id: None,
        };
    }

    /// Session-specific hook scope.
    #[must_use]
    pub fn session(server: Server, session_id: SessionId) -> Self {
        return Self {
            server,
            flag: None,
            target_id: Some(session_id.to_string()),
        };
    }

    /// Window-specific hook scope (`-w` flag).
    #[must_use]
    pub fn window(server: Server, window_id: WindowId) -> Self {
        return Self {
            server,
            flag: Some("-w"),
            target_id: Some(window_id.to_string()),
        };
    }

    /// Pane-specific hook scope (`-p` flag).
    #[must_use]
    pub fn pane(server: Server, pane_id: PaneId) -> Self {
        return Self {
            server,
            flag: Some("-p"),
            target_id: Some(pane_id.to_string()),
        };
    }

    /// Sets or replaces a hook with the given command sequence.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name, invalid command text, or a failed tmux update.
    pub fn set(&self, hook: &str, command: &CommandSequence) -> Result<()> {
        if !valid_string(hook) || hook.is_empty() {
            return Err(Error::InvalidArgument("invalid hook name".to_string()));
        }

        let mut args = Vec::new();

        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());
        args.push(command.to_command_text()?);

        let cmd = Command::with_args("set-hook", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Appends a command to an existing hook (`set-hook -a`).
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name, invalid command text, or a failed tmux update.
    pub fn append(&self, hook: &str, command: &CommandSequence) -> Result<()> {
        if !valid_string(hook) || hook.is_empty() {
            return Err(Error::InvalidArgument("invalid hook name".to_string()));
        }

        let mut args = vec!["-a".to_string()];
        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());
        args.push(command.to_command_text()?);

        let cmd = Command::with_args("set-hook", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Unsets/removes a hook definition (`set-hook -u`).
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name or a failed tmux update.
    pub fn unset(&self, hook: &str) -> Result<()> {
        if !valid_string(hook) || hook.is_empty() {
            return Err(Error::InvalidArgument("invalid hook name".to_string()));
        }

        let mut args = vec!["-u".to_string()];
        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());

        let cmd = Command::with_args("set-hook", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Executes the hook command immediately (`set-hook -R`).
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name or if tmux refuses to run the hook.
    pub fn run(&self, hook: &str) -> Result<()> {
        if !valid_string(hook) || hook.is_empty() {
            return Err(Error::InvalidArgument("invalid hook name".to_string()));
        }

        let mut args = vec!["-R".to_string()];
        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());

        let cmd = Command::with_args("set-hook", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Lists all hooks defined in this scope.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux cannot list the hooks or a returned hook record is malformed.
    pub fn list(&self) -> Result<Vec<HookEntry>> {
        let mut args = Vec::new();

        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }

        let cmd = Command::with_args("show-hooks", &args)?;
        let res = self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        let output_str = res.stdout_string()?;
        let mut out = Vec::new();

        for line in output_str.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((name, command)) = trimmed.split_once(' ') {
                out.push(HookEntry {
                    name: name.to_string(),
                    command: command.to_string(),
                });
            }
        }

        return Ok(out);
    }
}

impl Server {
    /// Binds a key sequence to run one or more commands via `bind-key`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid key, table, or command sequence, or if tmux rejects the binding.
    pub fn bind(
        &self,
        key: &Key,
        command: &CommandSequence,
        table: Option<&str>,
        repeat: bool,
        note: Option<&str>,
    ) -> Result<()> {
        if !key.is_valid() {
            return Err(Error::InvalidArgument("invalid key name".to_string()));
        }

        let mut args = Vec::new();

        if let Some(t) = table {
            if !valid_string(t) {
                return Err(Error::InvalidArgument("invalid table name".to_string()));
            }
            args.push("-T".to_string());
            args.push(t.to_string());
        }

        if repeat {
            args.push("-r".to_string());
        }

        if let Some(n) = note {
            if !valid_string(n) {
                return Err(Error::InvalidArgument("invalid note text".to_string()));
            }
            args.push("-N".to_string());
            args.push(n.to_string());
        }

        args.push(key.to_string());
        args.push(command.to_command_text()?);

        let cmd = Command::with_args("bind-key", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Unbinds a key via `unbind-key`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid key or table, or if tmux refuses to unbind the key.
    pub fn unbind(&self, key: &Key, table: Option<&str>) -> Result<()> {
        if !key.is_valid() {
            return Err(Error::InvalidArgument("invalid key name".to_string()));
        }

        let mut args = Vec::new();

        if let Some(t) = table {
            if !valid_string(t) {
                return Err(Error::InvalidArgument("invalid table name".to_string()));
            }
            args.push("-T".to_string());
            args.push(t.to_string());
        }

        args.push(key.to_string());

        let cmd = Command::with_args("unbind-key", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Returns a [`HookScope`] for global hooks.
    #[must_use]
    pub fn global_hooks(&self) -> HookScope {
        return HookScope::global(self.clone());
    }
}
