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
use crate::handles::{ClientName, PaneId, SessionId, WindowId};
use crate::records::{ClientInfo, PaneInfo};
use crate::server::ServerIdentity;

pub(crate) const GUARD_OK: &[u8] = b"rstmux-guard-ok\n";
const GUARD_SERVER_CHANGED: &[u8] = b"rstmux-guard-server-changed\n";
const GUARD_LINK_CHANGED: &[u8] = b"rstmux-guard-link-changed\n";
const GUARD_CLIENT_CHANGED: &[u8] = b"rstmux-guard-client-changed\n";
const GUARD_PANE_CHANGED: &[u8] = b"rstmux-guard-pane-changed\n";
pub(crate) const UNSUPPORTED_MARKER: &[u8] = b"rstmux-guard-unsupported-version\n";
/// Enough room to retain any complete guard outcome before applying payload limits.
pub(crate) const GUARD_OUTPUT_OVERHEAD: usize = UNSUPPORTED_MARKER.len();

pub(crate) fn startup_condition() -> String {
    return version_condition("#{version}", "#{t:input-buffer-size}");
}

fn version_condition(version: &str, evidence: &str) -> String {
    return format!(
        "#{{?#{{m:openbsd-*,{version}}},#{{?{evidence},1,0}},#{{m/r:^([a-zA-Z_-]+-)?(([4-9]|[1-9][0-9]+)[.][0-9]+|3[.]([7-9]|[1-9][0-9]+))([^0-9].*)?$|^master$|^next$,{version}}}}}"
    );
}

pub(crate) fn wrap_version(seq: &CommandSequence) -> Result<Command> {
    let mut commands = vec![marker(GUARD_OK)?];
    commands.extend(seq.commands().iter().cloned());
    let body = CommandSequence::new(commands).to_command_text()?;
    let unsupported = marker(UNSUPPORTED_MARKER)?.to_control_line()?;
    return Command::with_args(
        "if-shell",
        &["-F", &startup_condition(), &body, &unsupported],
    );
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
struct PaneCheck {
    id: PaneId,
    window_id: WindowId,
    session_id: Option<SessionId>,
    pid: Option<u32>,
    tty: String,
    dead: bool,
}

#[derive(Debug, Clone)]
struct GuardedClient {
    identity: ClientCheck,
    writable: Option<(Option<SessionId>, bool)>,
}

/// All preconditions for one mutation, evaluated before its first command.
#[derive(Debug, Clone, Default)]
pub(crate) struct GuardSet {
    identity: Option<ServerIdentity>,
    links: Vec<LinkCheck>,
    clients: Vec<GuardedClient>,
    panes: Vec<PaneCheck>,
}

impl GuardSet {
    pub(crate) fn new(identity: &ServerIdentity) -> Self {
        return Self {
            identity: Some(identity.clone()),
            ..Self::default()
        };
    }

    pub(crate) fn identity_only(&self) -> Self {
        return Self {
            identity: self.identity.clone(),
            ..Self::default()
        };
    }

    pub(crate) const fn has_identity(&self) -> bool {
        return self.identity.is_some();
    }

    pub(crate) fn add_identity(&mut self, identity: &ServerIdentity) -> Result<()> {
        if self
            .identity
            .as_ref()
            .is_some_and(|old| return old != identity)
        {
            return Err(Error::ServerChanged);
        }
        if self.identity.is_none() {
            self.identity = Some(identity.clone());
        }
        return Ok(());
    }

    pub(crate) fn merge(&mut self, other: &Self) -> Result<()> {
        if let Some(identity) = &other.identity {
            self.add_identity(identity)?;
        }
        for link in &other.links {
            self.add_link(link)?;
        }

        for client in &other.clients {
            self.add_client(&client.identity)?;
            if let Some(required) = &client.writable {
                #[expect(
                    clippy::expect_used,
                    reason = "add_client immediately above inserts or finds this exact client name"
                )]
                let existing = self
                    .clients
                    .iter_mut()
                    .find(|old| return old.identity.name == client.identity.name)
                    .expect("client was inserted above");
                if existing
                    .writable
                    .as_ref()
                    .is_some_and(|old| return old != required)
                {
                    return Err(Error::ClientChanged);
                }
                existing.writable = Some(required.clone());
            }
        }

        for pane in &other.panes {
            for old in &self.panes {
                if old.id == pane.id
                    && (old.window_id != pane.window_id
                        || old.pid != pane.pid
                        || old.tty != pane.tty
                        || old.dead != pane.dead)
                {
                    return Err(Error::PaneChanged);
                }
            }
            if !self.panes.contains(pane) {
                self.panes.push(pane.clone());
            }
        }
        return Ok(());
    }

    pub(crate) fn add_link(&mut self, link: &LinkCheck) -> Result<()> {
        for old in &self.links {
            if old.session_id == link.session_id
                && (old.index == link.index || old.window_id == link.window_id)
            {
                return if old == link {
                    Ok(())
                } else {
                    Err(Error::LinkChanged)
                };
            }
        }
        self.links.push(link.clone());
        return Ok(());
    }

    pub(crate) fn add_client(&mut self, client: &ClientCheck) -> Result<()> {
        if let Some(old) = self
            .clients
            .iter()
            .find(|old| return old.identity.name == client.name)
        {
            return if old.identity == *client {
                Ok(())
            } else {
                Err(Error::ClientChanged)
            };
        }
        self.clients.push(GuardedClient {
            identity: client.clone(),
            writable: None,
        });
        return Ok(());
    }

    pub(crate) fn add_pane(&mut self, pane: &PaneInfo) -> Result<()> {
        self.add_identity(pane.identity())?;
        let check = PaneCheck {
            id: pane.id.clone(),
            window_id: pane.window_id.clone(),
            session_id: pane.session_id.clone(),
            pid: pane.pid,
            tty: pane.tty.clone(),
            dead: pane.dead,
        };
        for old in &self.panes {
            if old.id == check.id {
                // Linked windows may be observed in multiple sessions. Both memberships
                // must survive, but the pane's incarnation must agree.
                if old.window_id != check.window_id
                    || old.pid != check.pid
                    || old.tty != check.tty
                    || old.dead != check.dead
                {
                    return Err(Error::PaneChanged);
                }
                if old.session_id == check.session_id {
                    return Ok(());
                }
            }
        }
        self.panes.push(check);
        return Ok(());
    }

    pub(crate) fn add_client_writable(&mut self, client: &ClientInfo) -> Result<()> {
        self.add_identity(client.identity())?;
        let check = ClientCheck {
            name: client.name.clone(),
            pid: client
                .pid
                .ok_or_else(|| return Error::Protocol("client missing pid".to_string()))?,
            created: client.created,
        };
        self.add_client(&check)?;

        let required = (client.session_id.clone(), client.control);
        #[expect(
            clippy::expect_used,
            reason = "add_client immediately above inserts or finds this exact client name"
        )]
        let old = self
            .clients
            .iter_mut()
            .find(|old| return old.identity.name == client.name)
            .expect("client was inserted above");
        if old
            .writable
            .as_ref()
            .is_some_and(|old| return old != &required)
        {
            return Err(Error::ClientChanged);
        }
        old.writable = Some(required);
        return Ok(());
    }

    pub(crate) fn scope(&self) -> GuardScope {
        return if !self.panes.is_empty() {
            GuardScope::Pane
        } else if !self.links.is_empty() {
            GuardScope::Link
        } else if !self.clients.is_empty() {
            GuardScope::Client
        } else {
            GuardScope::Server
        };
    }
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
    return client_condition_with(client, None);
}

fn client_condition_with(client: &ClientCheck, required: Option<&str>) -> String {
    let name_cond = format!(
        "#{{==:#{{client_name}},{}}}",
        format_bytes(client.name.as_str())
    );
    let pid_cond = format!("#{{==:#{{client_pid}},{}}}", client.pid);
    let created_cond = format!("#{{==:#{{client_created}},{}}}", client.created);
    let mut inner = format!("#{{&&:{name_cond},#{{&&:{pid_cond},{created_cond}}}}}");
    if let Some(required) = required {
        inner = format!("#{{&&:{inner},{required}}}");
    }

    return format!("#{{L:#{{?{inner},1,}}}}");
}

fn pane_condition(pane: &PaneCheck) -> String {
    let mut condition = format!(
        "#{{&&:#{{==:#{{pane_id}},{}}},#{{==:#{{window_id}},{}}}}}",
        pane.id.as_str(),
        pane.window_id.as_str()
    );
    condition = format!(
        "#{{&&:{condition},#{{==:#{{pane_dead}},{}}}}}",
        u8::from(pane.dead)
    );
    if let Some(pid) = pane.pid {
        condition = format!("#{{&&:{condition},#{{==:#{{pane_pid}},{pid}}}}}");
    }

    if !pane.tty.is_empty() {
        condition = format!(
            "#{{&&:{condition},#{{==:#{{pane_tty}},{}}}}}",
            format_bytes(&pane.tty)
        );
    }

    return condition;
}

/// Wraps a command list with every preflight condition before command zero.
pub(crate) fn wrap(seq: &CommandSequence, guards: &GuardSet) -> Result<Command> {
    let mut body = wrap_version(seq)?.to_control_line()?;

    for pane in guards.panes.iter().rev() {
        let mut condition = pane_condition(pane);
        let target = pane.session_id.as_ref().map_or_else(
            || return pane.id.as_str().to_string(),
            |session| {
                condition = format!("#{{W:#{{P:#{{?{condition},1,}}}}}}");
                return format!("{}:", session.as_str());
            },
        );
        body = Command::with_args(
            "if-shell",
            &[
                "-t",
                &target,
                "-F",
                &condition,
                &body,
                &marker(GUARD_PANE_CHANGED)?.to_control_line()?,
            ],
        )?
        .to_control_line()?;
    }

    for client in guards.clients.iter().rev() {
        let mut condition = client_condition(&client.identity);

        if let Some((session, allow_control)) = &client.writable {
            // These checks must share the same L: iteration as the client identity.
            let mut required = "#{==:#{client_readonly},0}".to_string();

            if !allow_control {
                required = format!("#{{&&:{required},#{{==:#{{client_control_mode}},0}}}}");
            }

            if let Some(session) = session {
                required = format!(
                    "#{{&&:{required},#{{==:#{{session_id}},{}}}}}",
                    session.as_str()
                );
            }

            condition = client_condition_with(&client.identity, Some(&required));
        }

        body = Command::with_args(
            "if-shell",
            &[
                "-F",
                &condition,
                &body,
                &marker(GUARD_CLIENT_CHANGED)?.to_control_line()?,
            ],
        )?
        .to_control_line()?;
    }

    for link in guards.links.iter().rev() {
        let target = format!("{}:", link.session_id.as_str());
        body = Command::with_args(
            "if-shell",
            &[
                "-t",
                &target,
                "-F",
                &link_condition(link),
                &body,
                &marker(GUARD_LINK_CHANGED)?.to_control_line()?,
            ],
        )?
        .to_control_line()?;
    }

    return match &guards.identity {
        Some(identity) => Command::with_args(
            "if-shell",
            &[
                "-F",
                &server_condition(identity),
                &body,
                &marker(GUARD_SERVER_CHANGED)?.to_control_line()?,
            ],
        ),
        None => Command::with_args("if-shell", &["-F", "1", &body]),
    };
}

/// Guards binary stdout without printing a success marker first. tmux's
/// file-output commands need the client's original stdout descriptor, which a
/// preceding `display-message -p` may already have closed.
pub(crate) fn wrap_raw(seq: &CommandSequence, identity: &ServerIdentity) -> Result<Command> {
    let failure = |bytes: &[u8]| -> Result<String> {
        // The empty option name is syntactically valid but always rejected at
        // execution, so the marker cannot be confused with successful raw data.
        return CommandSequence::new(vec![
            marker(bytes)?,
            Command::with_args("show-options", &["-s", "--", ""])?,
        ])
        .to_command_text();
    };
    let body = seq.to_command_text()?;
    let unsupported = failure(UNSUPPORTED_MARKER)?;
    let version = Command::with_args(
        "if-shell",
        &["-F", &startup_condition(), &body, &unsupported],
    )?
    .to_control_line()?;
    let changed = failure(GUARD_SERVER_CHANGED)?;
    return Command::with_args(
        "if-shell",
        &["-F", &server_condition(identity), &version, &changed],
    );
}

/// Successful binary output is opaque, including bytes resembling markers.
pub(crate) fn unwrap_raw(result: &mut CommandResult) -> Result<()> {
    if result.exit_code == Some(0) {
        return Ok(());
    }
    if result.stdout.starts_with(GUARD_SERVER_CHANGED) {
        return Err(Error::ServerChanged);
    }
    if result.stdout.starts_with(UNSUPPORTED_MARKER) {
        return Err(Error::Unsupported(
            "tmux version (requires 3.7+)".to_string(),
        ));
    }
    return Ok(());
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
    /// Guard additionally checking pane incarnation and observed membership.
    Pane,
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
    if result.stdout.starts_with(GUARD_PANE_CHANGED) {
        return Err(Error::PaneChanged);
    }
    if result.stdout.starts_with(UNSUPPORTED_MARKER) {
        return Err(Error::Unsupported(
            "tmux version (requires 3.7+)".to_string(),
        ));
    }
    if result.exit_code != Some(0) {
        // The guard itself failed before either branch ran (for example, no server).
        return match result.check_success("if-shell") {
            Err(error)
                if matches!(error.root_cause(), Error::NotFound(_))
                    && scope == GuardScope::Link =>
            {
                Err(error.replace_root_cause(Error::LinkChanged))
            }
            Err(error)
                if matches!(error.root_cause(), Error::NotFound(_))
                    && scope == GuardScope::Client =>
            {
                Err(error.replace_root_cause(Error::ClientChanged))
            }
            Err(error)
                if matches!(error.root_cause(), Error::NotFound(_))
                    && scope == GuardScope::Pane =>
            {
                Err(error.replace_root_cause(Error::PaneChanged))
            }
            Err(error) => Err(error),
            Ok(()) => Err(Error::Protocol("guard failed without status".to_string())),
        };
    }
    return Err(Error::Protocol("missing guard marker".to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TmuxTestServer;
    use crate::wire::{parse_words, split_sequence};
    use std::path::PathBuf;

    fn identity() -> ServerIdentity {
        return ServerIdentity {
            pid: 42,
            start_time: 1_700_000_000,
            socket_path: PathBuf::from("/tmp/s"),
            version: "3.7".to_string(),
        };
    }

    #[test]
    fn daemon_version_condition_checks_openbsd_evidence() {
        let server = TmuxTestServer::new().unwrap();
        for (version, evidence, expected) in [
            ("3.6", "#{l:}", "0"),
            ("3.6", "#{l:1}", "0"),
            ("3.7", "#{l:}", "1"),
            ("3.8", "#{l:}", "1"),
            ("openbsd-7.8", "#{l:}", "0"),
            ("openbsd-7.8", "#{l:1}", "1"),
        ] {
            let expression = version_condition(version, evidence);
            assert_eq!(
                server.format(None, &expression).unwrap(),
                expected.as_bytes(),
                "{version} {evidence}"
            );
        }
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
        let mut guards = GuardSet::new(&identity());
        guards.add_link(&link).unwrap();
        let wrapped = wrap(&seq, &guards).unwrap();
        assert_eq!(wrapped.name(), "if-shell");
        let [flag, condition, body, changed] = wrapped.args() else {
            panic!("unexpected guard args: {:?}", wrapped.args());
        };
        let flag = flag.as_text().unwrap();
        let condition = condition.as_text().unwrap();
        let body = body.as_text().unwrap();
        let changed = changed.as_text().unwrap();
        assert_eq!(flag, "-F");
        assert!(condition.contains("#{==:#{pid},42}"));
        assert!(changed.contains("server-changed"));

        let link_guard = parse_words(body).unwrap();
        assert_eq!(link_guard[..4], ["if-shell", "-t", "$1:", "-F"]);
        let version_guard = parse_words(&link_guard[5]).unwrap();
        assert_eq!(&version_guard[..2], ["if-shell", "-F"]);
        let inner = split_sequence(&version_guard[3]).unwrap();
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
