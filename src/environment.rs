//! Global and session-scoped tmux environment variable management.

use crate::command::{Command, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::handles::SessionId;
use crate::server::Server;
use crate::wire::valid_string;

/// An environment value, distinguishing missing entries from removal directives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvironmentValue {
    /// Present values include the empty string; missing and removed entries have no value.
    pub value: Option<String>,
    /// Whether tmux explicitly strips this variable from child environments.
    pub unset: bool,
    /// Whether the read selected the hidden environment table.
    pub hidden: bool,
}

/// One environment entry in the order returned by tmux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentEntry {
    /// Variable name.
    pub name: String,
    /// Value and removal state.
    pub value: EnvironmentValue,
}

/// Options for reading a single environment variable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GetEnvironmentOptions {
    /// Select hidden environment variables explicitly.
    pub hidden: bool,
}

/// Options for listing environment variables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListEnvironmentOptions {
    /// Include hidden environment variables.
    pub hidden: bool,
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

    /// Retrieves a normal environment variable, preserving missing, removed, and empty states.
    ///
    /// # Errors
    ///
    /// Fails for an invalid name, a tmux failure, invalid UTF-8, or malformed output.
    pub fn get(&self, name: &str) -> Result<EnvironmentValue> {
        return self.get_with(name, GetEnvironmentOptions::default());
    }

    /// Retrieves an environment variable with an explicit hidden-table selection.
    ///
    /// # Errors
    ///
    /// Fails for an invalid name, a tmux failure, invalid UTF-8, or malformed output.
    pub fn get_with(&self, name: &str, opts: GetEnvironmentOptions) -> Result<EnvironmentValue> {
        if !valid_stored_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }
        if !self.server.support().scalar_reads {
            return Err(Error::TransportUnsupported("environment reads".to_string()));
        }
        let mut args = self.base_args();

        if opts.hidden {
            args.push("-h".to_string());
        }
        args.extend(["-s".to_string(), "--".to_string(), name.to_string()]);
        let cmd = Command::with_args("show-environment", &args)?;
        let res = self.server.run_typed(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        if res.exit_code != Some(0)
            && res.stdout.is_empty()
            && res.stderr == format!("unknown variable: {name}\n").as_bytes()
        {
            return Ok(EnvironmentValue {
                hidden: opts.hidden,
                ..EnvironmentValue::default()
            });
        }
        res.check_success(cmd.name())?;
        let entries = parse_shell_environment(&res.stdout_string()?, opts.hidden)?;
        let mut entries = entries.into_iter();
        let Some(entry) = entries.next() else {
            return Ok(EnvironmentValue {
                hidden: opts.hidden,
                ..EnvironmentValue::default()
            });
        };
        if entry.name != name || entries.next().is_some() {
            return Err(environment_protocol_error());
        }
        return Ok(entry.value);
    }

    /// Sets an environment variable in this scope.
    ///
    /// # Errors
    ///
    /// Fails for an invalid name, a value containing NUL, or a tmux command or daemon failure.
    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        return self.change(name, Some(value), None);
    }

    /// Sets a hidden environment variable (`-h` flag).
    ///
    /// # Errors
    ///
    /// Fails for an invalid name, a value containing NUL, or a tmux command or daemon failure.
    pub fn set_hidden(&self, name: &str, value: &str) -> Result<()> {
        return self.change(name, Some(value), Some("-h"));
    }

    /// Deletes an environment variable from this table (`set-environment -u`).
    ///
    /// # Errors
    ///
    /// Fails for an invalid name or a tmux command or daemon failure.
    pub fn unset(&self, name: &str) -> Result<()> {
        return self.change(name, None, Some("-u"));
    }

    /// Marks an environment variable for removal from child environments (`set-environment -r`).
    ///
    /// # Errors
    ///
    /// Fails for an invalid name or a tmux command or daemon failure.
    pub fn remove(&self, name: &str) -> Result<()> {
        return self.change(name, None, Some("-r"));
    }

    /// Lists normal environment entries in tmux order.
    ///
    /// # Errors
    ///
    /// Fails on a tmux failure, invalid UTF-8, or malformed shell-quoted output.
    pub fn list(&self) -> Result<Vec<EnvironmentEntry>> {
        return self.list_with(ListEnvironmentOptions::default());
    }

    /// Lists environment entries with explicit hidden-table selection, in tmux order.
    ///
    /// # Errors
    ///
    /// Fails on a tmux failure, invalid UTF-8, or malformed shell-quoted output.
    pub fn list_with(&self, opts: ListEnvironmentOptions) -> Result<Vec<EnvironmentEntry>> {
        if !self.server.support().scalar_reads {
            return Err(Error::TransportUnsupported("environment reads".to_string()));
        }
        let cmd = self.list_command(opts)?;
        let res = self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return parse_shell_environment(&res.stdout_string()?, opts.hidden);
    }

    pub(crate) fn list_command(&self, opts: ListEnvironmentOptions) -> Result<Command> {
        let mut args = self.base_args();

        if opts.hidden {
            args.push("-h".to_string());
        }
        args.push("-s".to_string());
        return Command::with_args("show-environment", &args);
    }

    fn base_args(&self) -> Vec<String> {
        return self.session_id.as_ref().map_or_else(
            || return vec!["-g".to_string()],
            |session| return vec!["-t".to_string(), session.to_string()],
        );
    }

    pub(crate) fn change_command(
        &self,
        name: &str,
        value: Option<&str>,
        flag: Option<&str>,
    ) -> Result<Command> {
        if !valid_stored_name(name) {
            return Err(Error::InvalidArgument(format!(
                "invalid env name: {name:?}"
            )));
        }
        if value.is_some_and(|value| return !valid_string(value)) {
            return Err(Error::InvalidArgument("value contains NUL".to_string()));
        }
        let mut args = self.base_args();

        if let Some(flag) = flag {
            args.push(flag.to_string());
        }
        args.extend(["--".to_string(), name.to_string()]);
        if let Some(value) = value {
            args.push(value.to_string());
        }
        return Command::with_args("set-environment", &args);
    }

    fn change(&self, name: &str, value: Option<&str>, flag: Option<&str>) -> Result<()> {
        self.server.run_checked(
            &self.change_command(name, value, flag)?,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }
}

// tmux stores names that are not shell identifiers, such as exported bash functions
// (`BASH_FUNC_name%%`) inherited from a client. Whitespace and control bytes never
// appear in a well-formed record header.
fn valid_stored_name(name: &str) -> bool {
    return !name.is_empty()
        && name
            .bytes()
            .all(|b| return b > b' ' && b != b'=' && b != 0x7f);
}

fn environment_protocol_error() -> Error {
    return Error::Protocol("malformed show-environment -s output".to_string());
}

// Decodes `show-environment -s` records: `NAME="escaped"; export NAME;` or `unset NAME;`.
pub(crate) fn parse_shell_environment(
    mut rest: &str,
    hidden: bool,
) -> Result<Vec<EnvironmentEntry>> {
    let mut entries = Vec::new();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("unset ") {
            let (name, tail) = after
                .split_once(";\n")
                .ok_or_else(environment_protocol_error)?;
            if !valid_stored_name(name) {
                return Err(environment_protocol_error());
            }
            entries.push(EnvironmentEntry {
                name: name.to_string(),
                value: EnvironmentValue {
                    value: None,
                    unset: true,
                    hidden,
                },
            });
            rest = tail;
            continue;
        }

        let (name, after) = rest
            .split_once("=\"")
            .ok_or_else(environment_protocol_error)?;
        if !valid_stored_name(name) {
            return Err(environment_protocol_error());
        }
        let (value, tail) = unescape_shell_value(after)?;
        rest = tail
            .strip_prefix(&format!("; export {name};\n"))
            .ok_or_else(environment_protocol_error)?;
        entries.push(EnvironmentEntry {
            name: name.to_string(),
            value: EnvironmentValue {
                value: Some(value),
                unset: false,
                hidden,
            },
        });
    }

    return Ok(entries);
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
        let parsed = parse_shell_environment(
            concat!(
                "A=\"a\nFORGED=1\"; export A;\n",
                "B=\"q\\\"\\$\\`\\\\ x'y\"; export B;\n",
                "unset C;\n",
                "E=\"\"; export E;\n",
            ),
            false,
        )
        .unwrap();
        assert_eq!(
            parsed,
            vec![
                EnvironmentEntry {
                    name: "A".to_string(),
                    value: EnvironmentValue {
                        value: Some("a\nFORGED=1".to_string()),
                        unset: false,
                        hidden: false,
                    },
                },
                EnvironmentEntry {
                    name: "B".to_string(),
                    value: EnvironmentValue {
                        value: Some("q\"$`\\ x'y".to_string()),
                        unset: false,
                        hidden: false,
                    },
                },
                EnvironmentEntry {
                    name: "C".to_string(),
                    value: EnvironmentValue {
                        value: None,
                        unset: true,
                        hidden: false,
                    },
                },
                EnvironmentEntry {
                    name: "E".to_string(),
                    value: EnvironmentValue {
                        value: Some(String::new()),
                        unset: false,
                        hidden: false,
                    },
                },
            ]
        );
    }

    #[test]
    fn shell_environment_rejects_malformed_records() {
        for text in [
            "A=\"x\"\n",
            "A=\"x; export A;\n",
            "unset C",
            "=\"x\"; export ;\n",
        ] {
            assert!(
                parse_shell_environment(text, false).is_err(),
                "accepted {text:?}"
            );
        }
    }
}
