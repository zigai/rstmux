//! Framing parser for tmux control mode line protocol.

use std::str::{FromStr, from_utf8};
use std::time::SystemTime;

use crate::control::events::Event;
use crate::error::{Error, Result};
use crate::handles::{ClientName, PaneId, SessionId, WindowId};
use crate::layout::Layout;
use crate::wire::decode_octal;

/// A parsed control mode frame from the tmux control wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlFrame {
    /// `%begin timestamp command-number flags`
    Begin {
        /// Timestamp reported in %begin frame.
        timestamp: u64,
        /// Flags reported in %begin frame.
        flags: u32,
    },
    /// `%end timestamp command-number flags`
    End {
        /// Timestamp reported in %end frame.
        timestamp: u64,
        /// Flags reported in %end frame.
        flags: u32,
    },
    /// `%error timestamp command-number flags`
    Error {
        /// Timestamp reported in %error frame.
        timestamp: u64,
        /// Flags reported in %error frame.
        flags: u32,
    },
    /// A regular output data line between %begin and %end/%error.
    Data(Vec<u8>),
    /// An asynchronous event notification.
    Notification(Event),
}

/// Parses a single line of control mode output into a [`ControlFrame`].
pub fn parse_control_line(line: &[u8], now: SystemTime) -> Result<ControlFrame> {
    if matches!(line, b"%begin" | b"%end" | b"%error") {
        return Err(Error::Protocol("missing control frame header".to_string()));
    }
    if line.starts_with(b"%begin ") {
        let (ts, flags) = parse_frame_header(line.get(7..).unwrap_or(&[]))?;
        return Ok(ControlFrame::Begin {
            timestamp: ts,
            flags,
        });
    }

    if line.starts_with(b"%end ") {
        let (ts, flags) = parse_frame_header(line.get(5..).unwrap_or(&[]))?;
        return Ok(ControlFrame::End {
            timestamp: ts,
            flags,
        });
    }

    if line.starts_with(b"%error ") {
        let (ts, flags) = parse_frame_header(line.get(7..).unwrap_or(&[]))?;
        return Ok(ControlFrame::Error {
            timestamp: ts,
            flags,
        });
    }

    if line.starts_with(b"%") {
        let event = parse_notification(line, now)?;
        return Ok(ControlFrame::Notification(event));
    }

    return Ok(ControlFrame::Data(line.to_vec()));
}

fn parse_frame_header(bytes: &[u8]) -> Result<(u64, u32)> {
    let s = from_utf8(bytes)
        .map_err(|_| return Error::Protocol("invalid frame header utf-8".to_string()))?;
    let mut parts = s.split_whitespace();
    let ts = parse_number::<u64>(parts.next(), "timestamp")?;
    let _command_number = parse_number::<u64>(parts.next(), "command number")?;
    let flags = parse_number::<u32>(parts.next(), "flags")?;
    if parts.next().is_some() {
        return Err(Error::Protocol(
            "extra control frame header fields".to_string(),
        ));
    }
    return Ok((ts, flags));
}

fn parse_number<T: FromStr>(value: Option<&str>, field: &str) -> Result<T> {
    let value = value.ok_or_else(|| return Error::Protocol(format!("missing {field}")))?;
    if value.is_empty() || !value.bytes().all(|byte| return byte.is_ascii_digit()) {
        return Err(Error::Protocol(format!("invalid {field}: {value:?}")));
    }
    return value
        .parse()
        .map_err(|_| return Error::Protocol(format!("invalid {field}: {value:?}")));
}

fn parse_notification(line: &[u8], now: SystemTime) -> Result<Event> {
    let s = from_utf8(line)
        .map_err(|_| return Error::Protocol("notification is not utf-8".to_string()))?;
    let body = s.strip_prefix('%').unwrap_or(s);
    let (name, payload) = body.split_once(' ').unwrap_or((body, ""));

    match name {
        "client-detached" => {
            let client = ClientName::new(payload.trim())?;
            return Ok(Event::ClientDetached {
                client,
                received: now,
            });
        }
        "client-session-changed" => {
            let mut parts = payload.split_whitespace();
            let c_str = parts.next().unwrap_or_default();
            let s_str = parts.next().unwrap_or_default();
            let name_str = parts.next().unwrap_or_default();

            return Ok(Event::ClientSessionChanged {
                client: ClientName::new(c_str)?,
                session_id: SessionId::new(s_str)?,
                name: name_str.to_string(),
                received: now,
            });
        }
        "config-error" => {
            return Ok(Event::ConfigError {
                error: payload.to_string(),
                received: now,
            });
        }
        "continue" => {
            let pane_id = PaneId::new(payload.trim())?;
            return Ok(Event::Continue {
                pane_id,
                received: now,
            });
        }
        "exit" => {
            let reason = if payload.trim().is_empty() {
                None
            } else {
                Some(payload.trim().to_string())
            };
            return Ok(Event::Exit {
                reason,
                received: now,
            });
        }
        "extended-output" => {
            // %extended-output pane-id age ... : value
            if let Some((meta, val)) = payload.split_once(':') {
                let mut parts = meta.split_whitespace();
                let p_id_str = parts.next().unwrap_or_default();
                let age_str = parts.next().unwrap_or_default();
                let pane_id = PaneId::new(p_id_str)?;
                let age_ms = Some(parse_number::<u64>(Some(age_str), "output age")?);
                let data = decode_octal(val.trim_start().as_bytes(), 64 * 1024 * 1024)?;
                return Ok(Event::ExtendedOutput {
                    pane_id,
                    age_ms,
                    data,
                    received: now,
                });
            } else {
                let pane_id = PaneId::new(payload.trim())?;
                return Ok(Event::ExtendedOutput {
                    pane_id,
                    age_ms: None,
                    data: Vec::new(),
                    received: now,
                });
            }
        }
        "layout-change" => {
            let mut parts = payload.split_whitespace();
            let w_str = parts.next().unwrap_or_default();
            let l_str = parts.next().unwrap_or_default();
            let vl_str = parts.next().unwrap_or_default();
            let flags = parts.next().unwrap_or_default();

            let window_id = WindowId::new(w_str)?;
            let layout = Layout::new(l_str).unwrap_or_default();
            let visible_layout = if vl_str.is_empty() {
                None
            } else {
                Layout::new(vl_str).ok()
            };

            return Ok(Event::LayoutChange {
                window_id,
                layout,
                visible_layout,
                flags: flags.to_string(),
                received: now,
            });
        }
        "message" => {
            return Ok(Event::Message {
                message: payload.to_string(),
                received: now,
            });
        }
        "output" => {
            if let Some((p_str, octal_val)) = payload.split_once(' ') {
                let pane_id = PaneId::new(p_str)?;
                let data = decode_octal(octal_val.as_bytes(), 64 * 1024 * 1024)?;
                return Ok(Event::Output {
                    pane_id,
                    data,
                    received: now,
                });
            } else {
                let pane_id = PaneId::new(payload.trim())?;
                return Ok(Event::Output {
                    pane_id,
                    data: Vec::new(),
                    received: now,
                });
            }
        }
        "pane-mode-changed" => {
            let pane_id = PaneId::new(payload.trim())?;
            return Ok(Event::PaneModeChanged {
                pane_id,
                received: now,
            });
        }
        "paste-buffer-changed" => {
            return Ok(Event::PasteBufferChanged {
                name: payload.trim().to_string(),
                received: now,
            });
        }
        "paste-buffer-deleted" => {
            return Ok(Event::PasteBufferDeleted {
                name: payload.trim().to_string(),
                received: now,
            });
        }
        "pause" => {
            let pane_id = PaneId::new(payload.trim())?;
            return Ok(Event::Pause {
                pane_id,
                received: now,
            });
        }
        "session-changed" => {
            let mut parts = payload.split_whitespace();
            let s_str = parts.next().unwrap_or_default();
            let name_str = parts.next().unwrap_or_default();
            return Ok(Event::SessionChanged {
                session_id: SessionId::new(s_str)?,
                name: name_str.to_string(),
                received: now,
            });
        }
        "session-renamed" => {
            let name = if let Some((_, n)) = payload.split_once(' ') {
                n.trim().to_string()
            } else {
                payload.trim().to_string()
            };
            return Ok(Event::SessionRenamed {
                name,
                received: now,
            });
        }
        "session-window-changed" => {
            let mut parts = payload.split_whitespace();
            let s_str = parts.next().unwrap_or_default();
            let w_str = parts.next().unwrap_or_default();
            return Ok(Event::SessionWindowChanged {
                session_id: SessionId::new(s_str)?,
                window_id: WindowId::new(w_str)?,
                received: now,
            });
        }
        "sessions-changed" => return Ok(Event::SessionsChanged { received: now }),
        "subscription-changed" => {
            let (meta, val) = payload.split_once(':').unwrap_or((payload, ""));
            let mut parts = meta.split_whitespace();
            let sub_name = parts.next().unwrap_or_default().to_string();
            let session_id = parts.next().and_then(|s| return SessionId::new(s).ok());
            let window_id = parts.next().and_then(|w| return WindowId::new(w).ok());
            let _win_idx = parts.next();
            let pane_id = parts.next().and_then(|p| return PaneId::new(p).ok());

            return Ok(Event::SubscriptionChanged {
                name: sub_name,
                session_id,
                window_id,
                pane_id,
                value: val.trim_start().to_string(),
                received: now,
            });
        }
        "unlinked-window-add" => {
            let window_id = WindowId::new(payload.trim())?;
            return Ok(Event::UnlinkedWindowAdd {
                window_id,
                received: now,
            });
        }
        "unlinked-window-close" => {
            let window_id = WindowId::new(payload.trim())?;
            return Ok(Event::UnlinkedWindowClose {
                window_id,
                received: now,
            });
        }
        "unlinked-window-renamed" => {
            let window_id = WindowId::new(payload.trim())?;
            return Ok(Event::UnlinkedWindowRenamed {
                window_id,
                received: now,
            });
        }
        "window-add" => {
            let w_id_str = payload
                .split_whitespace()
                .next()
                .unwrap_or_else(|| return payload.trim());
            let window_id = WindowId::new(w_id_str)?;
            return Ok(Event::WindowAdd {
                window_id,
                received: now,
            });
        }
        "window-close" => {
            let window_id = WindowId::new(payload.trim())?;
            return Ok(Event::WindowClose {
                window_id,
                received: now,
            });
        }
        "window-pane-changed" => {
            let mut parts = payload.split_whitespace();
            let w_str = parts.next().unwrap_or_default();
            let p_str = parts.next().unwrap_or_default();
            return Ok(Event::WindowPaneChanged {
                window_id: WindowId::new(w_str)?,
                pane_id: PaneId::new(p_str)?,
                received: now,
            });
        }
        "window-renamed" => {
            let mut parts = payload.split_whitespace();
            let w_str = parts.next().unwrap_or_default();
            let name_str = parts.next().unwrap_or_default();
            return Ok(Event::WindowRenamed {
                window_id: WindowId::new(w_str)?,
                name: name_str.to_string(),
                received: now,
            });
        }
        _ => {
            return Ok(Event::Unknown {
                name: name.to_string(),
                payload: payload.to_string(),
                received: now,
            });
        }
    }
}
