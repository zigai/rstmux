//! Ambient tmux environment discovery via `$TMUX` and `$TMUX_PANE`.

use std::env;
use std::path::PathBuf;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::handles::{Pane, PaneID, Session, SessionID, Window, WindowID};
use crate::server::Server;

/// Details extracted from the ambient `$TMUX` and `$TMUX_PANE` environment variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentDiscovery {
    /// Socket path reported in `$TMUX`.
    pub socket_path: PathBuf,
    /// Tmux server PID reported in `$TMUX`.
    pub pid: u32,
    /// Canonical session ID reported in `$TMUX`.
    pub session_id: SessionID,
    /// Ambient pane ID from `$TMUX_PANE` if present.
    pub pane_id: Option<PaneID>,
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
pub fn discover_environment() -> Result<EnvironmentDiscovery> {
    let tmux_var = match env::var("TMUX") {
        Ok(v) if !v.is_empty() => v,
        _ => return Err(Error::NotInsideTmux),
    };

    let parts: Vec<&str> = tmux_var.split(',').collect();
    if parts.len() < 3 {
        return Err(Error::Protocol(format!(
            "malformed $TMUX variable: {tmux_var:?}"
        )));
    }

    let Some(socket_str) = parts.first() else {
        return Err(Error::Protocol("missing socket in $TMUX".to_string()));
    };
    let Some(pid_str) = parts.get(1) else {
        return Err(Error::Protocol("missing pid in $TMUX".to_string()));
    };
    let Some(session_str) = parts.get(2) else {
        return Err(Error::Protocol("missing session in $TMUX".to_string()));
    };

    let socket_path = PathBuf::from(socket_str);
    let pid = pid_str
        .parse::<u32>()
        .map_err(|_| return Error::Protocol(format!("invalid pid in $TMUX: {pid_str}")))?;
    let session_id = SessionID::new(format!("${session_str}"))?;

    let pane_id = env::var("TMUX_PANE")
        .ok()
        .and_then(|p| return PaneID::new(p).ok());

    return Ok(EnvironmentDiscovery {
        socket_path,
        pid,
        session_id,
        pane_id,
    });
}

/// Connects to the enclosing tmux server and discovers the current session, window, and pane.
///
/// Returns [`Error::NotInsideTmux`] if this process is not running inside a tmux session.
pub fn current() -> Result<CurrentSession> {
    let disc = discover_environment()?;
    let config = Config::new().with_socket_path(disc.socket_path);
    let server = Server::new(config)?;

    let target_str = if let Some(pane) = &disc.pane_id {
        pane.as_str().to_string()
    } else {
        disc.session_id.as_str().to_string()
    };

    let res = server.format_multi(
        Some(&target_str),
        &["#{session_id}", "#{window_id}", "#{pane_id}"],
    )?;

    let sess_id_str = res.first().ok_or_else(|| {
        return Error::Protocol("missing session_id in current discovery".to_string());
    })?;
    let win_id_str = res.get(1).ok_or_else(|| {
        return Error::Protocol("missing window_id in current discovery".to_string());
    })?;
    let pane_id_str = res.get(2).ok_or_else(|| {
        return Error::Protocol("missing pane_id in current discovery".to_string());
    })?;

    let sess_id = SessionID::new(sess_id_str)?;
    let win_id = WindowID::new(win_id_str)?;
    let pane_id = PaneID::new(pane_id_str)?;

    return Ok(CurrentSession {
        session: Session::from_id(server.clone(), sess_id),
        window: Window::from_id(server.clone(), win_id),
        pane: Pane::from_id(server.clone(), pane_id),
        server,
    });
}
