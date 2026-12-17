//! Ambient tmux environment discovery via `$TMUX` and `$TMUX_PANE`.

use std::env;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::handles::{Pane, PaneId, Session, SessionId, Window};
use crate::query::QueryOptions;
use crate::read::ReadRequest;
use crate::server::Server;

/// Details extracted from the ambient `$TMUX` and `$TMUX_PANE` environment variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentDiscovery {
    /// Socket path reported in `$TMUX`.
    pub socket_path: PathBuf,
    /// Tmux server PID reported in `$TMUX`.
    pub pid: u32,
    /// Canonical session ID reported in `$TMUX`.
    pub session_id: Option<SessionId>,
    /// Ambient pane ID from `$TMUX_PANE` if present.
    pub pane_id: Option<PaneId>,
}

/// Identifies the ambient session, window, and pane enclosing the current process.
#[derive(Debug, Clone)]
pub struct CurrentSession {
    /// The enclosing session handle.
    pub session: Session,
    /// The enclosing window handle.
    pub window: Window,
    /// The enclosing pane handle.
    pub pane: Pane,
    /// The underlying server handle.
    pub server: Server,
}

/// Parses ambient environment variables (`$TMUX`, `$TMUX_PANE`) into an [`EnvironmentDiscovery`].
///
/// Returns [`Error::NotInsideTmux`] if `$TMUX` is not set in the current process environment.
///
/// # Errors
///
/// Returns [`Error::NotInsideTmux`] if `$TMUX` is absent, or an error if its socket and process fields are malformed.
pub fn discover_environment() -> Result<EnvironmentDiscovery> {
    let tmux_var = env::var_os("TMUX").unwrap_or_default();
    let tmux_pane = match env::var("TMUX_PANE") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => {
            return Err(Error::InvalidArgument(
                "TMUX_PANE is not valid UTF-8".to_string(),
            ));
        }
    };
    return parse_environment(&tmux_var, tmux_pane.as_deref());
}

/// Parses explicit `$TMUX` and `$TMUX_PANE` values without reading the process environment.
///
/// `$TMUX` is `socket,pid[,session]`; fields are split from the end so socket paths may
/// contain commas. An empty `tmux` value returns [`Error::NotInsideTmux`].
///
/// # Errors
///
/// Returns [`Error::NotInsideTmux`] for an empty `$TMUX` value, or a protocol error for malformed socket, PID, or pane ID fields.
pub fn parse_environment(tmux: &OsStr, tmux_pane: Option<&str>) -> Result<EnvironmentDiscovery> {
    let bytes = tmux.as_bytes();
    if bytes.is_empty() {
        return Err(Error::NotInsideTmux);
    }
    let malformed = || return Error::Protocol(format!("malformed $TMUX variable: {tmux:?}"));
    if bytes.contains(&0) {
        return Err(malformed());
    }
    let mut parts = bytes.rsplitn(2, |byte| return *byte == b',');
    let last = parts.next().ok_or_else(malformed)?;
    let before = parts.next().ok_or_else(malformed)?;
    let mut preceding = before.rsplitn(2, |byte| return *byte == b',');
    let candidate = preceding.next().ok_or_else(malformed)?;
    let prefix = preceding.next();
    let (socket, pid_bytes, session_id) = if let Some(socket) = prefix.filter(|_| {
        return !candidate.is_empty() && candidate.iter().all(u8::is_ascii_digit);
    }) {
        if !last.is_ascii() {
            return Err(malformed());
        }
        // tmux writes -1 for a client without a session, as while it loads its configuration.
        let session_id = if last == b"-1" {
            None
        } else {
            let session: String = last.iter().copied().map(char::from).collect();
            Some(SessionId::new(format!("${session}"))?)
        };
        (socket, candidate, session_id)
    } else {
        (before, last, None)
    };
    let mut pid = 0u32;

    if pid_bytes.is_empty() || (pid_bytes.len() > 1 && pid_bytes.first() == Some(&b'0')) {
        return Err(malformed());
    }
    for &byte in pid_bytes {
        if !byte.is_ascii_digit() {
            return Err(malformed());
        }
        pid = pid
            .checked_mul(10)
            .and_then(|value| return value.checked_add(u32::from(byte - b'0')))
            .ok_or_else(malformed)?;
    }

    if pid == 0 || pid > i32::MAX as u32 {
        return Err(malformed());
    }
    let socket_path = PathBuf::from(OsString::from_vec(socket.to_vec()));
    if !socket_path.is_absolute() {
        return Err(malformed());
    }
    let pane_id = match tmux_pane {
        None | Some("") => None,
        Some(pane) => Some(PaneId::new(pane)?),
    };
    return Ok(EnvironmentDiscovery {
        socket_path,
        pid,
        session_id,
        pane_id,
    });
}

/// Connects to the enclosing tmux server and discovers the current session, window, and pane.
///
/// Returns [`Error::NotInsideTmux`] if this process is not running inside a tmux session,
/// and [`Error::ServerChanged`] if the daemon on the ambient socket is not the one that
/// set `$TMUX`.
///
/// # Errors
///
/// Returns an error if `$TMUX` is absent or malformed, the daemon cannot be probed, or the current session is missing.
pub fn current() -> Result<CurrentSession> {
    let tmux = env::var_os("TMUX").unwrap_or_default();
    let pane = env::var_os("TMUX_PANE");
    let pane = pane
        .as_deref()
        .map(|value| {
            return value.to_str().ok_or_else(|| {
                return Error::InvalidArgument("TMUX_PANE is not valid UTF-8".to_string());
            });
        })
        .transpose()?;
    return current_from(&tmux, pane);
}

/// Resolves the current context from explicit `$TMUX` and `$TMUX_PANE` values.
///
/// # Errors
///
/// Returns an error for malformed hints, a changed daemon, or a context that
/// cannot be resolved uniquely.
pub fn current_from(tmux: &OsStr, tmux_pane: Option<&str>) -> Result<CurrentSession> {
    let discovery = parse_environment(tmux, tmux_pane)?;
    let server = Server::new(Config::new().socket_path(&discovery.socket_path))?;
    return server.current_from_discovery(&discovery);
}

impl Server {
    /// Resolves explicit ambient hints against this server in one batched read.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidHandle`] for a different socket,
    /// [`Error::ServerChanged`] for a different daemon PID or reported socket,
    /// and [`Error::Inconsistent`] when the hints do not identify one context.
    pub fn current_from(&self, tmux: &OsStr, tmux_pane: Option<&str>) -> Result<CurrentSession> {
        return self.current_from_discovery(&parse_environment(tmux, tmux_pane)?);
    }

    fn current_from_discovery(&self, discovery: &EnvironmentDiscovery) -> Result<CurrentSession> {
        if self.endpoint().socket_path() != discovery.socket_path {
            return Err(Error::InvalidHandle(
                "current context names a different socket".to_string(),
            ));
        }

        let session_match = discovery
            .session_id
            .as_ref()
            .map(|id| format!("#{{==:#{{session_id}},{id}}}"));
        let (session_filter, window_filter, pane_filter) = if let Some(id) = &discovery.pane_id {
            let pane_match = format!("#{{==:#{{pane_id}},{id}}}");
            let window_match = format!("#{{P:#{{?{pane_match},1,}}}}");
            let session_filter = format!("#{{W:{window_match}}}");
            let session_filter = if let Some(session_match) = &session_match {
                format!("#{{&&:{session_match},{session_filter}}}")
            } else {
                session_filter
            };
            let window_filter = if let Some(session_match) = &session_match {
                format!("#{{&&:{session_match},{window_match}}}")
            } else {
                window_match
            };
            let pane_filter = if let Some(session_match) = &session_match {
                format!("#{{&&:{session_match},{pane_match}}}")
            } else {
                pane_match
            };

            (Some(session_filter), window_filter, pane_filter)
        } else {
            let window_match = session_match.as_ref().map_or_else(
                || return "#{window_active}".to_string(),
                |session_match| return format!("#{{&&:{session_match},#{{window_active}}}}"),
            );
            let pane_match = format!("#{{&&:{window_match},#{{pane_active}}}}");
            (session_match, window_match, pane_match)
        };
        let result = self.read(ReadRequest {
            sessions: Some(QueryOptions {
                filter: session_filter,
                ..QueryOptions::default()
            }),
            windows: Some(QueryOptions {
                filter: Some(window_filter),
                ..QueryOptions::default()
            }),
            panes: Some(QueryOptions {
                filter: Some(pane_filter),
                ..QueryOptions::default()
            }),
            ..ReadRequest::default()
        })?;

        if result.server.identity.pid != discovery.pid
            || result.server.identity.socket_path != discovery.socket_path
        {
            return Err(Error::ServerChanged);
        }

        let session = unique_context(
            result.sessions.iter().flatten().filter(|session| {
                return discovery
                    .session_id
                    .as_ref()
                    .is_none_or(|id| return *id == session.id);
            }),
            "session",
        )?;
        let link = unique_context(
            result.links.iter().flatten().filter(|link| {
                return link.session_id == session.id
                    && (discovery.pane_id.is_some() || link.active);
            }),
            "window link",
        )?;
        let window = unique_context(
            result
                .windows
                .iter()
                .flatten()
                .filter(|window| return window.id == link.window_id),
            "window",
        )?;
        let pane = unique_context(
            result.panes.iter().flatten().filter(|pane| {
                return pane.window_id == window.id
                    && discovery
                        .pane_id
                        .as_ref()
                        .map_or(pane.active, |id| return *id == pane.id);
            }),
            "pane",
        )?;
        let server = self.with_bound_identity(result.server.identity.clone());
        return Ok(CurrentSession {
            session: session.handle(server.clone())?,
            window: window.handle(server.clone())?,
            pane: pane.handle(server.clone())?,
            server,
        });
    }
}

fn unique_context<T>(mut values: impl Iterator<Item = T>, kind: &str) -> Result<T> {
    let value = values.next().ok_or_else(|| {
        return Error::Inconsistent(format!("current context has no matching {kind}"));
    })?;
    if values.next().is_some() {
        return Err(Error::Inconsistent(format!(
            "current context has multiple matching {kind}s"
        )));
    }
    return Ok(value);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_socket_paths_containing_commas() {
        let parsed = parse_environment(OsStr::new("/tmp/a,b/default,123,4"), Some("%7")).unwrap();
        assert_eq!(parsed.socket_path, PathBuf::from("/tmp/a,b/default"));
        assert_eq!(parsed.pid, 123);
        assert_eq!(parsed.session_id.unwrap().as_str(), "$4");
        assert_eq!(parsed.pane_id.unwrap().as_str(), "%7");
    }

    #[test]
    fn accepts_two_part_environment_and_checks_pid_range() {
        let parsed = parse_environment(OsStr::new("/tmp/a,b/socket,123"), None).unwrap();
        assert_eq!(parsed.socket_path, PathBuf::from("/tmp/a,b/socket"));
        assert_eq!(parsed.pid, 123);
        assert_eq!(parsed.session_id, None);
        for value in [
            "/tmp/socket,0,1",
            "/tmp/socket,2147483648,1",
            "/tmp/socket,01,1",
        ] {
            assert!(parse_environment(OsStr::new(value), None).is_err());
        }

        for value in ["/tmp/socket,1,1", "/tmp/socket,2147483647,1"] {
            assert!(parse_environment(OsStr::new(value), None).is_ok());
        }
    }

    #[test]
    fn sessionless_client_environment_has_no_session() {
        let parsed = parse_environment(OsStr::new("/tmp/a,b/socket,123,-1"), None).unwrap();
        assert_eq!(parsed.socket_path, PathBuf::from("/tmp/a,b/socket"));
        assert_eq!(parsed.pid, 123);
        assert_eq!(parsed.session_id, None);
    }

    #[test]
    fn rejects_malformed_values() {
        assert!(matches!(
            parse_environment(OsStr::new(""), None),
            Err(Error::NotInsideTmux)
        ));
        assert!(parse_environment(OsStr::new("relative,123"), None).is_err());
        assert!(parse_environment(OsStr::new("/tmp/s,1,1"), Some("7")).is_err());
        let raw = OsStr::from_bytes(b"/tmp/\xff,7,0");
        assert_eq!(
            parse_environment(raw, None)
                .unwrap()
                .socket_path
                .as_os_str()
                .as_bytes(),
            b"/tmp/\xff"
        );
    }

    #[cfg(feature = "testing")]
    #[test]
    fn resolves_explicit_hints_and_rejects_stale_or_ambiguous_context() {
        use crate::create::NewSessionOptions;
        use crate::testing::TmuxTestServer;

        let fixture = TmuxTestServer::new().unwrap();
        let server = fixture.server();
        let identity = server.probe().unwrap().identity;
        let session = server.require_session("fixture").unwrap();
        let pane = session.panes().unwrap().remove(0);
        let mut two_part = identity.socket_path.as_os_str().to_os_string();
        two_part.push(format!(",{}", identity.pid));
        let mut three_part = two_part.clone();
        three_part.push(format!(
            ",{}",
            session.id().as_str().strip_prefix('$').unwrap()
        ));

        let found = server
            .current_from(&three_part, Some(pane.id.as_str()))
            .unwrap();
        assert_eq!(found.session.id(), session.id());
        assert_eq!(found.window.id(), &pane.window_id);
        assert_eq!(found.pane.id(), &pane.id);
        assert_eq!(found.server.bound_identity(), Some(&identity));

        let active = server.current_from(&three_part, None).unwrap();
        assert_eq!(active.session.id(), session.id());
        assert_eq!(active.pane.id(), &pane.id);
        let by_pane = server
            .current_from(&two_part, Some(pane.id.as_str()))
            .unwrap();
        assert_eq!(by_pane.pane.id(), &pane.id);
        assert!(matches!(
            server.current_from(&three_part, Some("%999999999")),
            Err(Error::Inconsistent(_))
        ));

        let mut wrong_pid = identity.socket_path.as_os_str().to_os_string();
        wrong_pid.push(format!(",{}", if identity.pid == 1 { 2 } else { 1 }));
        assert!(matches!(
            server.current_from(&wrong_pid, None),
            Err(Error::ServerChanged)
        ));
        assert!(matches!(
            server.current_from(OsStr::new("/different/socket,1"), None),
            Err(Error::InvalidHandle(_))
        ));

        server
            .new_session(NewSessionOptions::default().name("other"))
            .unwrap();
        assert!(matches!(
            server.current_from(&two_part, None),
            Err(Error::Inconsistent(_))
        ));
    }
}
