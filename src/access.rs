//! Server socket access permissions for existing UNIX users and groups.

use crate::command::{Command, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::valid_string;

/// One user or group permitted to access a server socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessEntry {
    /// UNIX user or group name.
    pub name: String,
    /// Whether this entry names a group rather than a user.
    pub is_group: bool,
    /// Whether access is restricted to read-only clients.
    pub read_only: bool,
}

/// Permissions granted to a UNIX user or group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccessOptions {
    /// Interpret the principal as a UNIX group.
    pub is_group: bool,
    /// Grant read-only rather than read-write access.
    pub read_only: bool,
}

impl Server {
    /// Lists the current server socket access permissions in native order.
    ///
    /// # Errors
    /// Returns an error if querying fails or the reply is not UTF-8.
    pub fn access_list(&self) -> Result<Vec<AccessEntry>> {
        let result = self.run_report(&Command::with_args("server-access", &["-l"])?, None)?;
        return Ok(result
            .stdout_str()?
            .split('\n')
            .filter_map(parse_access_line)
            .collect());
    }

    /// Grants or updates access for an existing UNIX user or group.
    ///
    /// # Errors
    /// Returns an error for an empty/NUL-containing name or a rejected mutation.
    pub fn grant_access(&self, name: &str, opts: AccessOptions) -> Result<()> {
        validate_principal(name)?;

        let mut args = Vec::new();

        if opts.is_group {
            args.push("-g");
        }
        args.extend([if opts.read_only { "-r" } else { "-w" }, "--", name]);
        self.run_checked(&Command::with_args("server-access", &args)?, existing())?;
        return Ok(());
    }

    /// Revokes access for a UNIX user or group, detaching affected clients.
    ///
    /// # Errors
    /// Returns an error for an empty/NUL-containing name or a rejected mutation.
    pub fn revoke_access(&self, name: &str, is_group: bool) -> Result<()> {
        validate_principal(name)?;

        let mut args = vec!["-d"];
        if is_group {
            args.push("-g");
        }
        args.extend(["--", name]);
        self.run_checked(&Command::with_args("server-access", &args)?, existing())?;
        return Ok(());
    }
}

fn existing() -> RunOptions {
    return RunOptions {
        start: StartPolicy::ExistingOnly,
        input: None,
    };
}

fn validate_principal(name: &str) -> Result<()> {
    if name.is_empty() || !valid_string(name) {
        return Err(Error::InvalidArgument(
            "invalid access principal".to_string(),
        ));
    }
    return Ok(());
}

fn parse_access_line(line: &str) -> Option<AccessEntry> {
    let line = line.trim_matches(['\r', '\n']);
    let (name, permissions) = line.rsplit_once('(')?;
    let (permissions, _) = permissions.rsplit_once(')')?;
    let name = name.strip_suffix(' ').unwrap_or(name);
    let mut parts = permissions.split(',').map(str::trim);
    let first = parts.next()?;
    let (is_group, permission) = match parts.next() {
        None => (false, first),
        Some(permission) if matches!(first, "U" | "G") => (first == "G", permission),
        Some(_) => return None,
    };
    if parts.next().is_some() || !matches!(permission, "R" | "W") {
        return None;
    }
    return Some(AccessEntry {
        name: name.to_string(),
        is_group,
        read_only: permission == "R",
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_permissions_preserve_principal_whitespace() {
        for (line, name, is_group, read_only) in [
            ("alice (W)", "alice", false, false),
            ("team (G,R)", "team", true, true),
            ("user (office)  (U, W)\r", "user (office) ", false, false),
            ("unicode\u{2003} (R)", "unicode\u{2003}", false, true),
            ("\tleading\t (G,W)", "\tleading\t", true, false),
        ] {
            assert_eq!(
                parse_access_line(line),
                Some(AccessEntry {
                    name: name.to_string(),
                    is_group,
                    read_only,
                })
            );
        }
    }

    #[test]
    fn access_permissions_skip_malformed_lines() {
        for line in [
            "",
            "heading",
            "alice (",
            "alice (X)",
            "alice (G,X)",
            "alice (X,R)",
            "alice (G,R,W)",
        ] {
            assert_eq!(parse_access_line(line), None, "{line:?}");
        }
    }
}
