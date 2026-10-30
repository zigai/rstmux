//! Atomic identity guards for typed operations.
//!
//! A guarded operation runs as a single `if-shell -F` whose condition checks the daemon
//! identity (and, for window links, that the window still occupies its slot) in the same
//! command queue step as the operation itself. Probing first and acting afterwards would
//! need two processes and could act on a replacement daemon or a renumbered slot.
//!
//! The guard prints a marker before the wrapped commands run, so callers can distinguish
//! "identity changed, nothing sent" from the wrapped command's own output and failures.

use crate::command::{Command, CommandResult, CommandSequence};
use crate::error::{Error, Result};
use crate::handles::{ClientName, SessionId, WindowId};
use crate::server::ServerIdentity;

const GUARD_OK: &[u8] = b"rstmux-guard-ok\n";
const GUARD_SERVER_CHANGED: &[u8] = b"rstmux-guard-server-changed\n";
const GUARD_LINK_CHANGED: &[u8] = b"rstmux-guard-link-changed\n";
const GUARD_CLIENT_CHANGED: &[u8] = b"rstmux-guard-client-changed\n";

/// A window expected at a slot index of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkCheck {
    pub(crate) session_id: SessionId,
    pub(crate) window_id: WindowId,
    pub(crate) index: usize,
}

/// An attached client expected to match a name, pid, and creation timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClientCheck {
    pub(crate) name: ClientName,
    pub(crate) pid: u32,
    pub(crate) created: i64,
}

fn marker(bytes: &[u8]) -> Result<Command> {
    let text = String::from_utf8_lossy(bytes);
    return Command::with_args("display-message", &["-p", text.trim_end()]);
}

fn server_condition(identity: &ServerIdentity) -> String {
    // Both operands are decimal numbers, so neither can inject format syntax.
    return format!(
        "#{{&&:#{{==:#{{pid}},{}}},#{{==:#{{start_time}},{}}}}}",
        identity.pid, identity.start_time
    );
}

fn link_condition(link: &LinkCheck) -> String {
    // Iterates windows of the exact session: a missing or renumbered slot evaluates to
    // an empty (false) result instead of letting tmux's fuzzy target lookup retarget.
    return format!(
        "#{{W:#{{?#{{&&:#{{==:#{{window_id}},{}}},#{{==:#{{window_index}},{}}}}},1,}}}}",
        link.window_id.as_str(),
        link.index
    );
}

// Printable ASCII can carry format syntax, so it is encoded as `#{a:N}`. Other
// characters cannot, and `#{a:N}` would not reproduce non-ASCII bytes.
pub(crate) fn format_bytes(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if !(' '..='~').contains(&c) {
            out.push(c);
            continue;
        }
        out.push_str("#{a:");
        out.push_str(&u32::from(c).to_string());
        out.push('}');
    }
    return out;
}

fn client_condition(client: &ClientCheck) -> String {
    let name_cond = format!(
        "#{{==:#{{client_name}},{}}}",
        format_bytes(client.name.as_str())
    );
    let pid_cond = format!("#{{==:#{{client_pid}},{}}}", client.pid);
    let created_cond = format!("#{{==:#{{client_created}},{}}}", client.created);
    let inner = format!("#{{&&:{name_cond},#{{&&:{pid_cond},{created_cond}}}}}");

    return format!("#{{L:#{{?{inner},1,}}}}");
}

/// Wraps `seq` so it only runs on the daemon described by `identity`.
pub(crate) fn wrap(
    seq: &CommandSequence,
    identity: &ServerIdentity,
    link: Option<&LinkCheck>,
    client: Option<&ClientCheck>,
) -> Result<Command> {
    let mut commands = vec![marker(GUARD_OK)?];
    commands.extend(seq.commands().iter().cloned());
    let mut body = CommandSequence::new(commands).to_command_text()?;

    if let Some(client) = client {
        let changed = marker(GUARD_CLIENT_CHANGED)?.to_control_line()?;
        body = Command::with_args(
            "if-shell",
            &["-F", &client_condition(client), &body, &changed],
        )?
        .to_control_line()?;
    }

    if let Some(link) = link {
        let target = format!("{}:", link.session_id.as_str());
        let changed = marker(GUARD_LINK_CHANGED)?.to_control_line()?;
        body = Command::with_args(
            "if-shell",
            &["-t", &target, "-F", &link_condition(link), &body, &changed],
        )?
        .to_control_line()?;
    }

    let changed = marker(GUARD_SERVER_CHANGED)?.to_control_line()?;
    return Command::with_args(
        "if-shell",
        &["-F", &server_condition(identity), &body, &changed],
    );
}

/// Scope of the identity guard check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum GuardScope {
    /// Guard checking only daemon PID and start time.
    #[default]
    Server,
    /// Guard additionally checking that the window link occupies its slot.
    Link,
    /// Guard additionally checking client terminal identity.
    Client,
}

/// Strips the guard marker from `result`, reporting identity changes as errors.
///
/// Failures of the wrapped commands are left in `result` for the caller to classify.
pub(crate) fn unwrap(result: &mut CommandResult, scope: GuardScope) -> Result<()> {
    if result.stdout.starts_with(GUARD_OK) {
        result.stdout.drain(..GUARD_OK.len());
        return Ok(());
    }
    if result.stdout.starts_with(GUARD_SERVER_CHANGED) {
        return Err(Error::ServerChanged);
    }
    if result.stdout.starts_with(GUARD_LINK_CHANGED) {
        return Err(Error::LinkChanged);
    }
    if result.stdout.starts_with(GUARD_CLIENT_CHANGED) {
        return Err(Error::ClientChanged);
    }
    if result.exit_code != Some(0) {
        // The guard itself failed before either branch ran (for example, no server).
        return match result.check_success("if-shell") {
            Err(Error::NotFound(_)) if scope == GuardScope::Link => Err(Error::LinkChanged),
            Err(Error::NotFound(_)) if scope == GuardScope::Client => Err(Error::ClientChanged),
            Err(error) => Err(error),
            Ok(()) => Err(Error::Protocol("guard failed without status".to_string())),
        };
    }
    return Err(Error::Protocol("missing guard marker".to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{parse_words, split_sequence};
    use std::path::PathBuf;

    fn identity() -> ServerIdentity {
        return ServerIdentity {
            pid: 42,
            start_time: 1_700_000_000,
            socket_path: PathBuf::from("/tmp/s"),
            version: "3.6".to_string(),
        };
    }

    #[test]
    fn guarded_commands_round_trip_through_the_command_parser() {
        let seq = CommandSequence::new(vec![
            Command::with_args("send-keys", &["-t", "%1", "-l", "--", "a \"b\" $HOME ~ ;"])
                .unwrap(),
        ]);
        let link = LinkCheck {
            session_id: SessionId::new("$1").unwrap(),
            window_id: WindowId::new("@2").unwrap(),
            index: 3,
        };
        let wrapped = wrap(&seq, &identity(), Some(&link), None).unwrap();
        assert_eq!(wrapped.name(), "if-shell");
        let [flag, condition, body, changed] = wrapped.args() else {
            panic!("unexpected guard args: {:?}", wrapped.args());
        };
        assert_eq!(flag, "-F");
        assert!(condition.contains("#{==:#{pid},42}"));
        assert!(changed.contains("server-changed"));

        let link_guard = parse_words(body).unwrap();
        assert_eq!(link_guard[..4], ["if-shell", "-t", "$1:", "-F"]);
        let inner = split_sequence(&link_guard[5]).unwrap();
        assert_eq!(inner.len(), 2);
        assert_eq!(
            parse_words(&inner[1]).unwrap(),
            ["send-keys", "-t", "%1", "-l", "--", "a \"b\" $HOME ~ ;"]
        );
    }

    #[test]
    fn unwrap_strips_marker_and_reports_changes() {
        let mut ok = CommandResult {
            stdout: b"rstmux-guard-ok\n%5\n".to_vec(),
            stderr: Vec::new(),
            exit_code: Some(0),
        };
        unwrap(&mut ok, GuardScope::Server).unwrap();
        assert_eq!(ok.stdout, b"%5\n");

        let mut changed = CommandResult {
            stdout: b"rstmux-guard-link-changed\n".to_vec(),
            stderr: Vec::new(),
            exit_code: Some(0),
        };
        assert!(matches!(
            unwrap(&mut changed, GuardScope::Link),
            Err(Error::LinkChanged)
        ));

        let mut missing = CommandResult {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_code: Some(0),
        };
        assert!(matches!(
            unwrap(&mut missing, GuardScope::Server),
            Err(Error::Protocol(_))
        ));

        let mut client_changed = CommandResult {
            stdout: b"rstmux-guard-client-changed\n".to_vec(),
            stderr: Vec::new(),
            exit_code: Some(0),
        };
        assert!(matches!(
            unwrap(&mut client_changed, GuardScope::Client),
            Err(Error::ClientChanged)
        ));
    }
}
