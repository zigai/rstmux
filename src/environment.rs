//! Global and session-scoped tmux environment variable management.

use std::collections::HashMap;

use crate::command::{Command, RunOptions, StartPolicy};
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::valid_string;

fn valid_env_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    return chars.all(|c| return c.is_ascii_alphanumeric() || c == '_');
}

/// Scope target for tmux environment variables (`set-environment` / `show-environment`).
#[derive(Debug, Clone)]
pub struct EnvironmentScope {
    server: Server,
    session_id: Option<String>,
}

impl EnvironmentScope {
    /// Global environment scope (`-g` flag).
    #[must_use]
    pub const fn global(server: Server) -> Self {
        return Self {
            server,
            session_id: None,
        };
    }

    /// Session-specific environment scope.
    #[must_use]
    pub fn session(server: Server, session_id: impl Into<String>) -> Self {
        return Self {
            server,
            session_id: Some(session_id.into()),
        };
    }

    /// Retrieves the value of an environment variable.
    ///
    /// Returns `Ok(Some(val))` if set, `Ok(None)` if unset or removed, or an error.
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }

        let mut args = Vec::new();
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.clone());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());

        let cmd = Command::new("show-environment", &args)?;
        let res = self.server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        let mut out = if res.exit_code == Some(0) && !res.stdout.is_empty() {
            res.stdout_string()?
        } else {
            String::new()
        };

        if out.is_empty() {
            let mut hidden_args = args;
            hidden_args.insert(hidden_args.len().saturating_sub(1), "-h".to_string());
            let hidden_cmd = Command::new("show-environment", &hidden_args)?;
            if let Ok(hidden_res) = self.server.run_with(
                hidden_cmd,
                RunOptions {
                    start: StartPolicy::ExistingOnly,
                    input: None,
                },
            ) {
                if hidden_res.exit_code == Some(0) {
                    out = hidden_res.stdout_string()?;
                }
            }
        }

        if out.is_empty() {
            return Ok(None);
        }

        let stripped = out.strip_suffix('\n').unwrap_or(&out);
        let stripped = stripped.strip_suffix('\r').unwrap_or(stripped);
        if stripped.starts_with('-') {
            return Ok(None);
        }

        if let Some((_, val)) = stripped.split_once('=') {
            return Ok(Some(val.to_string()));
        }
        return Ok(Some(String::new()));
    }
    /// Sets an environment variable in this scope.
    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }
        if !valid_string(value) {
            return Err(Error::InvalidArgument("value contains NUL".to_string()));
        }

        let mut args = Vec::new();
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.clone());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());
        args.push(value.to_string());

        let cmd = Command::new("set-environment", &args)?;
        self.server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Sets a hidden environment variable (`-h` flag).
    pub fn set_hidden(&self, name: &str, value: &str) -> Result<()> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }
        if !valid_string(value) {
            return Err(Error::InvalidArgument("value contains NUL".to_string()));
        }

        let mut args = vec!["-h".to_string()];
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.clone());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());
        args.push(value.to_string());

        let cmd = Command::new("set-environment", &args)?;
        self.server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Marks an environment variable as unset (`set-environment -u`).
    pub fn unset(&self, name: &str) -> Result<()> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }

        let mut args = vec!["-u".to_string()];
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.clone());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());

        let cmd = Command::new("set-environment", &args)?;
        self.server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Removes an environment variable from the table completely (`set-environment -r`).
    pub fn remove(&self, name: &str) -> Result<()> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }

        let mut args = vec!["-r".to_string()];
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.clone());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());

        let cmd = Command::new("set-environment", &args)?;
        self.server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Lists all environment variables in this scope.
    pub fn list(&self) -> Result<HashMap<String, Option<String>>> {
        let mut args = Vec::new();
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.clone());
        } else {
            args.push("-g".to_string());
        }

        let cmd = Command::new("show-environment", &args)?;
        let res = self.server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Ok(HashMap::new());
        }

        let out = res.stdout_string()?;
        let mut map = HashMap::new();

        for line in out.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            if let Some(stripped) = trimmed.strip_prefix('-') {
                map.insert(stripped.to_string(), None);
            } else if let Some((k, v)) = trimmed.split_once('=') {
                map.insert(k.to_string(), Some(v.to_string()));
            }
        }

        return Ok(map);
    }
}

impl Server {
    /// Returns an [`EnvironmentScope`] for global server environment variables.
    #[must_use]
    pub fn global_environment(&self) -> EnvironmentScope {
        return EnvironmentScope::global(self.clone());
    }
}
