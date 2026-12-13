//! Framing parser for tmux control mode line protocol.
//!
//! Lines are parsed as bytes: tmux copies pane output bytes of 0x80 and above verbatim,
//! and splits multibyte characters across `%output` notifications.

use std::error::Error as StdError;
use std::str::{FromStr, from_utf8};
use std::time::SystemTime;

use crate::control::events::Event;
use crate::error::{Error, Result};
use crate::handles::{ClientName, PaneId, SessionId, WindowId};
use crate::layout::Layout;
use crate::wire::decode_octal;

const MAX_NOTIFICATION_DATA: usize = 64 * 1024 * 1024;

/// A parsed control mode frame from the tmux control wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlFrame {
    /// `%begin timestamp command-number flags`
    Begin {
        /// Timestamp reported in %begin frame.
        timestamp: u64,
        /// Server-assigned command number shared by the matching %end or %error.
        number: u64,
        /// Flags reported in %begin frame (1 for commands sent by this client).
        flags: u32,
    },
    /// `%end timestamp command-number flags`
    End {
        /// Timestamp reported in %end frame.
        timestamp: u64,
        /// Server-assigned command number of the matching %begin.
        number: u64,
        /// Flags reported in %end frame.
        flags: u32,
    },
    /// `%error timestamp command-number flags`
    Error {
        /// Timestamp reported in %error frame.
        timestamp: u64,
        /// Server-assigned command number of the matching %begin.
        number: u64,
        /// Flags reported in %error frame.
        flags: u32,
    },
    /// A regular output data line between %begin and %end/%error.
    Data(Vec<u8>),
    /// An asynchronous event notification.
    Notification(Event),
}

/// Parses a single line of control mode output into a [`ControlFrame`].
///
/// Unrecognized notification names produce [`Event::Unknown`]; malformed recognized
/// notifications are protocol errors.
///
/// # Errors
///
/// Returns [`Error::Protocol`] for malformed frame headers, invalid UTF-8 in protocol
/// fields, or invalid metadata in a recognized notification.
pub fn parse_control_line(line: &[u8], now: SystemTime) -> Result<ControlFrame> {
    if matches!(line, b"%begin" | b"%end" | b"%error") {
        return Err(Error::Protocol("missing control frame header".to_string()));
    }
    if let Some(header) = line.strip_prefix(b"%begin ") {
        let (timestamp, number, flags) = parse_frame_header(header)?;
        return Ok(ControlFrame::Begin {
            timestamp,
            number,
            flags,
        });
    }
    if let Some(header) = line.strip_prefix(b"%end ") {
        let (timestamp, number, flags) = parse_frame_header(header)?;
        return Ok(ControlFrame::End {
            timestamp,
            number,
            flags,
        });
    }
    if let Some(header) = line.strip_prefix(b"%error ") {
        let (timestamp, number, flags) = parse_frame_header(header)?;
        return Ok(ControlFrame::Error {
            timestamp,
            number,
            flags,
        });
    }
    if let Some(body) = line.strip_prefix(b"%") {
        return parse_notification(body, now).map(ControlFrame::Notification);
    }
    return Ok(ControlFrame::Data(line.to_vec()));
}

fn parse_frame_header(bytes: &[u8]) -> Result<(u64, u64, u32)> {
    let s = from_utf8(bytes)
        .map_err(|source| return Error::protocol_source("invalid frame header utf-8", source))?;
    let mut parts = s.split(' ');
    let timestamp = parse_number::<u64>(parts.next(), "timestamp")?;
    let number = parse_number::<u64>(parts.next(), "command number")?;
    let flags = parse_number::<u32>(parts.next(), "flags")?;

    if parts.next().is_some() {
        return Err(Error::Protocol(
            "extra control frame header fields".to_string(),
        ));
    }
    return Ok((timestamp, number, flags));
}

fn parse_number<T: FromStr>(value: Option<&str>, field: &str) -> Result<T>
where
    T::Err: StdError + Send + Sync + 'static,
{
    let value = value.ok_or_else(|| return Error::Protocol(format!("missing {field}")))?;
    if value.is_empty() || !value.bytes().all(|byte| return byte.is_ascii_digit()) {
        return Err(Error::Protocol(format!("invalid {field}: {value:?}")));
    }
    return value.parse().map_err(|source| {
        return Error::protocol_source(format!("invalid {field}: {value:?}"), source);
    });
}

/// Splits off the next space-delimited field, returning it and the remaining bytes.
fn next_field(bytes: &[u8]) -> (&[u8], &[u8]) {
    let mut parts = bytes.splitn(2, |&byte| return byte == b' ');
    return (parts.next().unwrap_or(bytes), parts.next().unwrap_or(&[]));
}

fn field_str<'bytes>(bytes: &'bytes [u8], field: &str) -> Result<&'bytes str> {
    return from_utf8(bytes)
        .map_err(|source| return Error::protocol_source(format!("{field} is not utf-8"), source));
}

// Names and messages are human-readable text; tmux does not escape them, so invalid
// UTF-8 is replaced rather than failing the connection.
pub(crate) const SUBSCRIPTION_VALUE_PREFIX: &str = "RSTMUX-SUB-1:";

fn subscription_value(bytes: &[u8]) -> Result<(Option<SessionId>, String)> {
    let value = text(bytes);
    let (session, encoded) = if let Some(tagged) = value.strip_prefix("RSTMUX-SUB-SESSION-1:") {
        let (session, encoded) = tagged.split_once(':').ok_or_else(|| {
            return Error::Protocol("invalid subscription session tag".to_string());
        })?;
        (Some(SessionId::new(session)?), encoded)
    } else if let Some(encoded) = value.strip_prefix(SUBSCRIPTION_VALUE_PREFIX) {
        (None, encoded)
    } else {
        return Ok((None, value));
    };

    let mut decoded = String::with_capacity(encoded.len());

    let mut rest = encoded;

    while let Some((before, after)) = rest.split_once('%') {
        decoded.push_str(before);
        rest = after;

        for (escape, replacement) in [("0A", '\n'), ("0D", '\r'), ("25", '%')] {
            if let Some(after_escape) = rest.strip_prefix(escape) {
                decoded.push(replacement);
                rest = after_escape;
                break;
            }
        }
        if rest.len() == after.len() {
            decoded.push('%');
        }
    }
    decoded.push_str(rest);
    return Ok((session, decoded));
}

fn text(bytes: &[u8]) -> String {
    return String::from_utf8_lossy(bytes).into_owned();
}

fn pane_id(bytes: &[u8]) -> Result<PaneId> {
    return PaneId::new(field_str(bytes, "pane ID")?);
}

fn window_id(bytes: &[u8]) -> Result<WindowId> {
    return WindowId::new(field_str(bytes, "window ID")?);
}

fn session_id(bytes: &[u8]) -> Result<SessionId> {
    return SessionId::new(field_str(bytes, "session ID")?);
}

fn optional_id<T>(bytes: &[u8], parse: fn(&[u8]) -> Result<T>) -> Result<Option<T>> {
    if bytes == b"-" || bytes.is_empty() {
        return Ok(None);
    }
    return parse(bytes).map(Some);
}

// `%extended-output` and `%subscription-changed` separate metadata from the value with
// exactly " : "; the value keeps any leading spaces.
fn split_value(payload: &[u8]) -> Result<(&[u8], &[u8])> {
    let at = payload
        .windows(3)
        .position(|window| return window == b" : ")
        .ok_or_else(|| return Error::Protocol("missing value separator".to_string()))?;
    let after_separator = at.checked_add(3).ok_or_else(|| {
        return Error::Protocol("invalid value separator offset".to_string());
    })?;
    let key = payload.get(..at).ok_or_else(|| {
        return Error::Protocol("invalid value separator offset".to_string());
    })?;
    let value = payload.get(after_separator..).ok_or_else(|| {
        return Error::Protocol("invalid value separator offset".to_string());
    })?;

    return Ok((key, value));
}

fn single_field(payload: &[u8], field: &str) -> Result<()> {
    if payload.is_empty() || payload.contains(&b' ') {
        return Err(Error::Protocol(format!("malformed {field}")));
    }
    return Ok(());
}

fn parse_notification(body: &[u8], received: SystemTime) -> Result<Event> {
    let (name, payload) = next_field(body);
    let name = field_str(name, "notification name")?;

    match name {
        "client-detached" => {
            return Ok(Event::ClientDetached {
                client: ClientName::new(text(payload))?,
                received,
            });
        }
        "client-session-changed" => {
            let (client, rest) = next_field(payload);
            let (session, name) = next_field(rest);
            return Ok(Event::ClientSessionChanged {
                client: ClientName::new(text(client))?,
                session_id: session_id(session)?,
                name: text(name),
                received,
            });
        }
        "config-error" => {
            return Ok(Event::ConfigError {
                error: text(payload),
                received,
            });
        }
        "continue" => {
            single_field(payload, "continue")?;
            return Ok(Event::Continue {
                pane_id: pane_id(payload)?,
                received,
            });
        }
        "exit" => {
            let reason = (!payload.is_empty()).then(|| return text(payload));
            return Ok(Event::Exit { reason, received });
        }
        "extended-output" => {
            let (meta, value) = split_value(payload)?;
            let (pane, rest) = next_field(meta);
            let (age, _) = next_field(rest);
            return Ok(Event::ExtendedOutput {
                pane_id: pane_id(pane)?,
                age_ms: Some(parse_number::<u64>(
                    Some(field_str(age, "output age")?),
                    "output age",
                )?),
                data: decode_octal(value, MAX_NOTIFICATION_DATA)?,
                received,
            });
        }
        "layout-change" => {
            let (window, rest) = next_field(payload);
            let (layout, rest) = next_field(rest);
            let (visible, flags) = next_field(rest);
            return Ok(Event::LayoutChange {
                window_id: window_id(window)?,
                layout: Layout::new(field_str(layout, "layout")?)?,
                visible_layout: if visible.is_empty() {
                    None
                } else {
                    Some(Layout::new(field_str(visible, "visible layout")?)?)
                },
                flags: text(flags),
                received,
            });
        }
        "message" => {
            return Ok(Event::Message {
                message: text(payload),
                received,
            });
        }
        "output" => {
            let (pane, value) = next_field(payload);
            return Ok(Event::Output {
                pane_id: pane_id(pane)?,
                data: decode_octal(value, MAX_NOTIFICATION_DATA)?,
                received,
            });
        }
        "pane-mode-changed" => {
            single_field(payload, "pane-mode-changed")?;
            return Ok(Event::PaneModeChanged {
                pane_id: pane_id(payload)?,
                received,
            });
        }
        "paste-buffer-changed" => {
            return Ok(Event::PasteBufferChanged {
                name: text(payload),
                received,
            });
        }
        "paste-buffer-deleted" => {
            return Ok(Event::PasteBufferDeleted {
                name: text(payload),
                received,
            });
        }
        "pause" => {
            single_field(payload, "pause")?;
            return Ok(Event::Pause {
                pane_id: pane_id(payload)?,
                received,
            });
        }
        "session-changed" => {
            let (session, name) = next_field(payload);
            return Ok(Event::SessionChanged {
                session_id: session_id(session)?,
                name: text(name),
                received,
            });
        }
        "session-renamed" => {
            let (session, name) = next_field(payload);
            return Ok(Event::SessionRenamed {
                session_id: session_id(session)?,
                name: text(name),
                received,
            });
        }
        "session-window-changed" => {
            let (session, window) = next_field(payload);
            return Ok(Event::SessionWindowChanged {
                session_id: session_id(session)?,
                window_id: window_id(window)?,
                received,
            });
        }
        "sessions-changed" => return Ok(Event::SessionsChanged { received }),
        "subscription-changed" => {
            let (meta, value) = split_value(payload)?;
            let (name, rest) = next_field(meta);
            let (session, rest) = next_field(rest);
            let (window, rest) = next_field(rest);
            let (window_index, rest) = next_field(rest);
            let (pane, _) = next_field(rest);
            let (target_session, value) = subscription_value(value)?;
            let window_index = match field_str(window_index, "window index")? {
                "-" => None,
                value => Some(parse_number::<usize>(Some(value), "window index")?),
            };
            return Ok(Event::SubscriptionChanged {
                name: text(name),
                session_id: target_session.or(optional_id(session, session_id)?),
                window_id: optional_id(window, window_id)?,
                window_index,
                pane_id: optional_id(pane, pane_id)?,
                value,
                received,
            });
        }
        "unlinked-window-add" => {
            single_field(payload, "unlinked-window-add")?;
            return Ok(Event::UnlinkedWindowAdd {
                window_id: window_id(payload)?,
                received,
            });
        }
        "unlinked-window-close" => {
            single_field(payload, "unlinked-window-close")?;
            return Ok(Event::UnlinkedWindowClose {
                window_id: window_id(payload)?,
                received,
            });
        }
        "unlinked-window-renamed" => {
            let (window, name) = next_field(payload);
            return Ok(Event::UnlinkedWindowRenamed {
                window_id: window_id(window)?,
                name: text(name),
                received,
            });
        }
        "window-add" => {
            let (window, _) = next_field(payload);
            return Ok(Event::WindowAdd {
                window_id: window_id(window)?,
                received,
            });
        }
        "window-close" => {
            single_field(payload, "window-close")?;
            return Ok(Event::WindowClose {
                window_id: window_id(payload)?,
                received,
            });
        }
        "window-pane-changed" => {
            let (window, pane) = next_field(payload);
            return Ok(Event::WindowPaneChanged {
                window_id: window_id(window)?,
                pane_id: pane_id(pane)?,
                received,
            });
        }
        "window-renamed" => {
            let (window, name) = next_field(payload);
            return Ok(Event::WindowRenamed {
                window_id: window_id(window)?,
                name: text(name),
                received,
            });
        }
        _ => {
            if name.is_empty() {
                return Err(Error::Protocol("empty notification name".to_string()));
            }
            return Ok(Event::Unknown {
                name: name.to_string(),
                payload: text(payload),
                received,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(line: &[u8]) -> Event {
        let Ok(ControlFrame::Notification(event)) =
            parse_control_line(line, SystemTime::UNIX_EPOCH)
        else {
            panic!("expected notification for {line:?}");
        };
        return event;
    }

    #[test]
    fn output_accepts_bytes_that_are_not_utf8() {
        let Event::Output { data, .. } = event(b"%output %1 \xc3") else {
            panic!("expected output");
        };
        assert_eq!(data, b"\xc3");
    }

    #[test]
    fn names_keep_embedded_spaces() {
        assert!(matches!(
            event(b"%session-changed $1 my session"),
            Event::SessionChanged { name, .. } if name == "my session"
        ));
        assert!(matches!(
            event(b"%window-renamed @2 build logs"),
            Event::WindowRenamed { name, .. } if name == "build logs"
        ));
        assert!(matches!(
            event(b"%session-renamed $3 new name"),
            Event::SessionRenamed { session_id, name, .. }
                if session_id.as_str() == "$3" && name == "new name"
        ));
        assert!(matches!(
            event(b"%unlinked-window-renamed @4 other name"),
            Event::UnlinkedWindowRenamed { window_id, name, .. }
                if window_id.as_str() == "@4" && name == "other name"
        ));
        assert!(matches!(
            event(b"%client-session-changed /dev/pts/1 $1 a b"),
            Event::ClientSessionChanged { name, .. } if name == "a b"
        ));
    }

    #[test]
    fn values_keep_leading_spaces() {
        assert!(matches!(
            event(b"%extended-output %1 5 :   indented"),
            Event::ExtendedOutput { data, .. } if data == b"  indented"
        ));
        assert!(matches!(
            event(b"%subscription-changed sub $0 - - - :  value"),
            Event::SubscriptionChanged { value, window_id: None, .. } if value == " value"
        ));
    }

    #[test]
    fn frame_headers_carry_command_numbers() {
        assert_eq!(
            parse_control_line(b"%end 10 42 1", SystemTime::UNIX_EPOCH).unwrap(),
            ControlFrame::End {
                timestamp: 10,
                number: 42,
                flags: 1
            }
        );
    }

    #[test]
    fn subscription_window_index_rejects_malformed_values() {
        for bad in ["99999999999999999999999999", "+1", "-1", "abc"] {
            let line = format!("%subscription-changed sub $0 - {bad} %1 : v");
            let parsed = parse_control_line(line.as_bytes(), SystemTime::UNIX_EPOCH);
            assert!(parsed.is_err(), "{bad} -> {parsed:?}");
        }

        assert!(
            parse_control_line(
                b"%subscription-changed sub $0 - : v",
                SystemTime::UNIX_EPOCH
            )
            .is_err()
        );
        assert!(matches!(
            event(b"%subscription-changed sub $0 - 0 %1 : v"),
            Event::SubscriptionChanged {
                window_index: Some(0),
                ..
            }
        ));
    }
}
