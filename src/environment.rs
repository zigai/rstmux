//! Global and session-scoped tmux environment variable management.

use std::collections::HashMap;

use crate::command::{Command, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::handles::SessionId;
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
    session_id: Option<SessionId>,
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
    pub fn session(server: Server, session_id: SessionId) -> Self {
        return Self {
            server,
            session_id: Some(session_id),
        };
    }

    /// Retrieves the value of an environment variable.
    ///
    /// Returns `Ok(Some(val))` if set, `Ok(None)` if unset or removed, or an error.
    ///
    /// # Errors
    ///
    /// Fails for an invalid variable name, a tmux command or daemon failure, or invalid UTF-8
    /// in the response.
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }

        let mut args = Vec::new();
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.to_string());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());

        let mut out = String::new();
        for hidden in [false, true] {
            if hidden {
                args.insert(args.len().saturating_sub(1), "-h".to_string());
            }
            let cmd = Command::with_args("show-environment", &args)?;
            let res = self.server.run_typed(
                &cmd,
                RunOptions {
                    start: StartPolicy::ExistingOnly,
                    input: None,
                },
            )?;
            if res.exit_code != Some(0)
                && String::from_utf8_lossy(&res.stderr).trim()
                    == format!("unknown variable: {name}")
            {
                continue;
            }
            res.check_success(cmd.name())?;
            out = res.into_stdout_string()?;

            if !out.is_empty() {
                break;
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
    ///
    /// # Errors
    ///
    /// Fails for an invalid name, a value containing NUL, or a tmux command or daemon failure.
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
            args.push(s.to_string());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());
        args.push(value.to_string());

        let cmd = Command::with_args("set-environment", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Sets a hidden environment variable (`-h` flag).
    ///
    /// # Errors
    ///
    /// Fails for an invalid name, a value containing NUL, or a tmux command or daemon failure.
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
            args.push(s.to_string());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());
        args.push(value.to_string());

        let cmd = Command::with_args("set-environment", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Marks an environment variable as unset (`set-environment -u`).
    ///
    /// # Errors
    ///
    /// Fails for an invalid name or a tmux command or daemon failure.
    pub fn unset(&self, name: &str) -> Result<()> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }

        let mut args = vec!["-u".to_string()];
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.to_string());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());

        let cmd = Command::with_args("set-environment", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Removes an environment variable from the table completely (`set-environment -r`).
    ///
    /// # Errors
    ///
    /// Fails for an invalid name or a tmux command or daemon failure.
    pub fn remove(&self, name: &str) -> Result<()> {
        if !valid_env_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }

        let mut args = vec!["-r".to_string()];
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.to_string());
        } else {
            args.push("-g".to_string());
        }
        args.push(name.to_string());

        let cmd = Command::with_args("set-environment", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Lists all environment variables in this scope.
    ///
    /// Variables marked for removal from the child environment map to `None`.
    ///
    /// # Errors
    ///
    /// Fails if tmux cannot list the variables, or if its output is invalid UTF-8 or
    /// malformed shell-quoted environment data.
    pub fn list(&self) -> Result<HashMap<String, Option<String>>> {
        let mut args = Vec::new();
        if let Some(s) = &self.session_id {
            args.push("-t".to_string());
            args.push(s.to_string());
        } else {
            args.push("-g".to_string());
        }
        // Plain output cannot distinguish an embedded newline from the next entry;
        // `-s` quotes every value unambiguously.
        args.push("-s".to_string());

        let cmd = Command::with_args("show-environment", &args)?;
        let res = self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        return parse_shell_environment(&res.stdout_string()?);
    }
}

// Listings can hold names that are not shell identifiers, such as exported bash
// functions (`BASH_FUNC_name%%`) inherited from a client. Whitespace and control bytes
// never appear in a well-formed record header.
fn valid_listed_name(name: &str) -> bool {
    return !name.is_empty()
        && name
            .bytes()
            .all(|b| return b > b' ' && b != b'=' && b != 0x7f);
}

fn environment_protocol_error() -> Error {
    return Error::Protocol("malformed show-environment -s output".to_string());
}

// Decodes `show-environment -s` records: `NAME="escaped"; export NAME;` or `unset NAME;`.
fn parse_shell_environment(mut rest: &str) -> Result<HashMap<String, Option<String>>> {
    let mut map = HashMap::new();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("unset ") {
            let (name, tail) = after
                .split_once(";\n")
                .ok_or_else(environment_protocol_error)?;
            if !valid_listed_name(name) {
                return Err(environment_protocol_error());
            }
            map.insert(name.to_string(), None);
            rest = tail;
            continue;
        }

        let (name, after) = rest
            .split_once("=\"")
            .ok_or_else(environment_protocol_error)?;
        if !valid_listed_name(name) {
            return Err(environment_protocol_error());
        }
        let (value, tail) = unescape_shell_value(after)?;
        rest = tail
            .strip_prefix(&format!("; export {name};\n"))
            .ok_or_else(environment_protocol_error)?;
        map.insert(name.to_string(), Some(value));
    }

    return Ok(map);
}

fn unescape_shell_value(text: &str) -> Result<(String, &str)> {
    let mut value = String::new();

    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                let tail = text
                    .get(at.saturating_add(1)..)
                    .ok_or_else(environment_protocol_error)?;
                return Ok((value, tail));
            }
            '\\' => {
                let (_, escaped) = chars.next().ok_or_else(environment_protocol_error)?;
                value.push(escaped);
            }
            _ => value.push(c),
        }
    }
    return Err(environment_protocol_error());
}

impl Server {
    /// Returns an [`EnvironmentScope`] for global server environment variables.
    #[must_use]
    pub fn global_environment(&self) -> EnvironmentScope {
        return EnvironmentScope::global(self.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_environment_keeps_embedded_newlines_and_escapes() {
        let parsed = parse_shell_environment(concat!(
            "A=\"a\nFORGED=1\"; export A;\n",
            "B=\"q\\\"\\$\\`\\\\ x'y\"; export B;\n",
            "unset C;\n",
            "E=\"\"; export E;\n",
        ))
        .unwrap();
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed["A"].as_deref(), Some("a\nFORGED=1"));
        assert_eq!(parsed["B"].as_deref(), Some("q\"$`\\ x'y"));
        assert_eq!(parsed["C"], None);
        assert_eq!(parsed["E"].as_deref(), Some(""));
    }

    #[test]
    fn shell_environment_rejects_malformed_records() {
        for text in [
            "A=\"x\"\n",
            "A=\"x; export A;\n",
            "unset C",
            "=\"x\"; export ;\n",
        ] {
            assert!(parse_shell_environment(text).is_err(), "accepted {text:?}");
        }
    }
}
