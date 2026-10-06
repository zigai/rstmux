//! Ambient tmux environment discovery via `$TMUX` and `$TMUX_PANE`.

use std::env;
use std::path::PathBuf;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::handles::inner::Handle;
use crate::handles::{Pane, PaneId, Session, SessionId, Window, WindowId};
use crate::server::Server;

/// Details extracted from the ambient `$TMUX` and `$TMUX_PANE` environment variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentDiscovery {
    /// Socket path reported in `$TMUX`.
    pub socket_path: PathBuf,
    /// Tmux server PID reported in `$TMUX`.
    pub pid: u32,
    /// Canonical session ID reported in `$TMUX`.
    pub session_id: SessionId,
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
    let tmux_var = env::var("TMUX").unwrap_or_default();
    let tmux_pane = env::var("TMUX_PANE").ok();
    return parse_environment(&tmux_var, tmux_pane.as_deref());
}

/// Parses explicit `$TMUX` and `$TMUX_PANE` values without reading the process environment.
///
/// `$TMUX` is `socket,pid,session`; fields are split from the end so socket paths may
/// contain commas. An empty `tmux` value returns [`Error::NotInsideTmux`].
///
/// # Errors
///
/// Returns [`Error::NotInsideTmux`] for an empty `$TMUX` value, or a protocol error for malformed socket, PID, or pane ID fields.
pub fn parse_environment(tmux: &str, tmux_pane: Option<&str>) -> Result<EnvironmentDiscovery> {
    if tmux.is_empty() {
        return Err(Error::NotInsideTmux);
    }
    let malformed = || return Error::Protocol(format!("malformed $TMUX variable: {tmux:?}"));
    let mut parts = tmux.rsplitn(3, ',');
    let (Some(session_str), Some(pid_str), Some(socket_str)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(malformed());
    };

    if socket_str.is_empty() || socket_str.contains('\0') {
        return Err(malformed());
    }
    let pid = pid_str.parse::<u32>().map_err(|source| {
        return Error::protocol_source(format!("invalid pid in $TMUX: {pid_str}"), source);
    })?;
    let session_id = SessionId::new(format!("${session_str}"))?;
    let pane_id = match tmux_pane {
        None | Some("") => None,
        Some(pane) => Some(PaneId::new(pane)?),
    };

    return Ok(EnvironmentDiscovery {
        socket_path: PathBuf::from(socket_str),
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
    let disc = discover_environment()?;
    let config = Config::new().socket_path(disc.socket_path);
    let server = Server::new(config)?;
    let handle = Handle::probe(server.clone())?;

    if handle.origin().pid != disc.pid {
        return Err(Error::ServerChanged);
    }

    let target_str = if let Some(pane) = &disc.pane_id {
        pane.as_str().to_string()
    } else {
        disc.session_id.as_str().to_string()
    };

    let res = server.format_multi(
        Some(&target_str),
        &["#{session_id}", "#{window_id}", "#{pane_id}"],
    )?;
    let [sess_id_str, win_id_str, pane_id_str] = res.as_slice() else {
        return Err(Error::Protocol(
            "unexpected current discovery response".to_string(),
        ));
    };

    let sess_id = SessionId::new(sess_id_str)?;
    let win_id = WindowId::new(win_id_str)?;
    let pane_id = PaneId::new(pane_id_str)?;

    return Ok(CurrentSession {
        session: Session::from_handle(handle.sibling(), sess_id),
        window: Window::from_handle(handle.sibling(), win_id),
        pane: Pane::from_handle(handle, pane_id),
        server,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_socket_paths_containing_commas() {
        let parsed = parse_environment("/tmp/a,b/default,123,4", Some("%7")).unwrap();
        assert_eq!(parsed.socket_path, PathBuf::from("/tmp/a,b/default"));
        assert_eq!(parsed.pid, 123);
        assert_eq!(parsed.session_id.as_str(), "$4");
        assert_eq!(parsed.pane_id.unwrap().as_str(), "%7");
    }

    #[test]
    fn rejects_malformed_values() {
        assert!(matches!(
            parse_environment("", None),
            Err(Error::NotInsideTmux)
        ));
        assert!(parse_environment("/tmp/s,123", None).is_err());
        assert!(parse_environment("/tmp/s,x,1", None).is_err());
        assert!(parse_environment("/tmp/s,1,1", Some("7")).is_err());
    }
}
