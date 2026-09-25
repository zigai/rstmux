//! Typed event notifications emitted by tmux control mode (`-C` / `-CC`).

use std::fmt;
use std::time::SystemTime;

use crate::handles::{ClientName, PaneId, SessionId, WindowId};
use crate::layout::Layout;

/// A typed tmux control mode notification event.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// `%client-detached client`
    ClientDetached {
        /// Client terminal name that detached.
        client: ClientName,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%client-session-changed client session-id name`
    ClientSessionChanged {
        /// Client terminal name.
        client: ClientName,
        /// Session ID now displayed on the client.
        session_id: SessionId,
        /// Human-readable session name.
        name: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%config-error error`
    ConfigError {
        /// Error message description.
        error: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%continue pane-id`
    Continue {
        /// Pane ID whose output was resumed.
        pane_id: PaneId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%exit [reason]`
    Exit {
        /// Optional exit reason reported by tmux.
        reason: Option<String>,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%extended-output pane-id age ... : value`
    ExtendedOutput {
        /// Pane ID that produced the output.
        pane_id: PaneId,
        /// Age in milliseconds if reported.
        age_ms: Option<u64>,
        /// Raw decoded output bytes.
        data: Vec<u8>,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%layout-change window-id window-layout window-visible-layout window-flags`
    LayoutChange {
        /// Window ID whose layout changed.
        window_id: WindowId,
        /// New serialized layout geometry.
        layout: Layout,
        /// Visible layout geometry if different.
        visible_layout: Option<Layout>,
        /// Window flags string.
        flags: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%message message`
    Message {
        /// Message text string.
        message: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%output pane-id value`
    Output {
        /// Pane ID that produced output.
        pane_id: PaneId,
        /// Decoded terminal output bytes.
        data: Vec<u8>,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%pane-mode-changed pane-id`
    PaneModeChanged {
        /// Target pane ID.
        pane_id: PaneId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%paste-buffer-changed name`
    PasteBufferChanged {
        /// Buffer name that changed.
        name: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%paste-buffer-deleted name`
    PasteBufferDeleted {
        /// Buffer name that was deleted.
        name: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%pause pane-id`
    Pause {
        /// Pane ID whose output was paused.
        pane_id: PaneId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%session-changed session-id name`
    SessionChanged {
        /// Target session ID.
        session_id: SessionId,
        /// New session name.
        name: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%session-renamed session-id name`
    SessionRenamed {
        /// Session ID that was renamed.
        session_id: SessionId,
        /// New session name.
        name: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%session-window-changed session-id window-id`
    SessionWindowChanged {
        /// Session ID.
        session_id: SessionId,
        /// Active window ID in this session.
        window_id: WindowId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%sessions-changed`
    SessionsChanged {
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%subscription-changed name session-id window-id window-index pane-id ... : value`
    SubscriptionChanged {
        /// Subscription name.
        name: String,
        /// Associated session ID.
        session_id: Option<SessionId>,
        /// Associated window ID.
        window_id: Option<WindowId>,
        /// Associated pane ID.
        pane_id: Option<PaneId>,
        /// Value string.
        value: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%unlinked-window-add window-id`
    UnlinkedWindowAdd {
        /// Window ID.
        window_id: WindowId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%unlinked-window-close window-id`
    UnlinkedWindowClose {
        /// Window ID.
        window_id: WindowId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%unlinked-window-renamed window-id name`
    UnlinkedWindowRenamed {
        /// Window ID.
        window_id: WindowId,
        /// New window name.
        name: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%window-add window-id`
    WindowAdd {
        /// Window ID.
        window_id: WindowId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%window-close window-id`
    WindowClose {
        /// Window ID.
        window_id: WindowId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%window-pane-changed window-id pane-id`
    WindowPaneChanged {
        /// Window ID.
        window_id: WindowId,
        /// Active pane ID in this window.
        pane_id: PaneId,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// `%window-renamed window-id name`
    WindowRenamed {
        /// Window ID.
        window_id: WindowId,
        /// New window name.
        name: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
    /// Unknown or forward-compatible notification.
    Unknown {
        /// Raw notification name without percent sign.
        name: String,
        /// Raw notification payload text.
        payload: String,
        /// Timestamp when event was received.
        received: SystemTime,
    },
}

impl Event {
    pub(crate) const fn pane_id(&self) -> Option<&PaneId> {
        match self {
            Self::Continue { pane_id, .. }
            | Self::ExtendedOutput { pane_id, .. }
            | Self::Output { pane_id, .. }
            | Self::PaneModeChanged { pane_id, .. }
            | Self::Pause { pane_id, .. }
            | Self::WindowPaneChanged { pane_id, .. } => return Some(pane_id),
            Self::SubscriptionChanged { pane_id, .. } => return pane_id.as_ref(),
            Self::ClientDetached { .. }
            | Self::ClientSessionChanged { .. }
            | Self::ConfigError { .. }
            | Self::Exit { .. }
            | Self::LayoutChange { .. }
            | Self::Message { .. }
            | Self::PasteBufferChanged { .. }
            | Self::PasteBufferDeleted { .. }
            | Self::SessionChanged { .. }
            | Self::SessionRenamed { .. }
            | Self::SessionWindowChanged { .. }
            | Self::SessionsChanged { .. }
            | Self::UnlinkedWindowAdd { .. }
            | Self::UnlinkedWindowClose { .. }
            | Self::UnlinkedWindowRenamed { .. }
            | Self::WindowAdd { .. }
            | Self::WindowClose { .. }
            | Self::WindowRenamed { .. }
            | Self::Unknown { .. } => return None,
        }
    }

    /// Returns the raw notification name reported by tmux without the leading percent sign.
    #[must_use]
    pub fn raw_name(&self) -> &str {
        match self {
            Self::ClientDetached { .. } => return "client-detached",
            Self::ClientSessionChanged { .. } => return "client-session-changed",
            Self::ConfigError { .. } => return "config-error",
            Self::Continue { .. } => return "continue",
            Self::Exit { .. } => return "exit",
            Self::ExtendedOutput { .. } => return "extended-output",
            Self::LayoutChange { .. } => return "layout-change",
            Self::Message { .. } => return "message",
            Self::Output { .. } => return "output",
            Self::PaneModeChanged { .. } => return "pane-mode-changed",
            Self::PasteBufferChanged { .. } => return "paste-buffer-changed",
            Self::PasteBufferDeleted { .. } => return "paste-buffer-deleted",
            Self::Pause { .. } => return "pause",
            Self::SessionChanged { .. } => return "session-changed",
            Self::SessionRenamed { .. } => return "session-renamed",
            Self::SessionWindowChanged { .. } => return "session-window-changed",
            Self::SessionsChanged { .. } => return "sessions-changed",
            Self::SubscriptionChanged { .. } => return "subscription-changed",
            Self::UnlinkedWindowAdd { .. } => return "unlinked-window-add",
            Self::UnlinkedWindowClose { .. } => return "unlinked-window-close",
            Self::UnlinkedWindowRenamed { .. } => return "unlinked-window-renamed",
            Self::WindowAdd { .. } => return "window-add",
            Self::WindowClose { .. } => return "window-close",
            Self::WindowPaneChanged { .. } => return "window-pane-changed",
            Self::WindowRenamed { .. } => return "window-renamed",
            Self::Unknown { name, .. } => return name.as_str(),
        }
    }

    /// Returns the timestamp when this event was received.
    #[must_use]
    pub const fn received(&self) -> SystemTime {
        match self {
            Self::ClientDetached { received, .. }
            | Self::ClientSessionChanged { received, .. }
            | Self::ConfigError { received, .. }
            | Self::Continue { received, .. }
            | Self::Exit { received, .. }
            | Self::ExtendedOutput { received, .. }
            | Self::LayoutChange { received, .. }
            | Self::Message { received, .. }
            | Self::Output { received, .. }
            | Self::PaneModeChanged { received, .. }
            | Self::PasteBufferChanged { received, .. }
            | Self::PasteBufferDeleted { received, .. }
            | Self::Pause { received, .. }
            | Self::SessionChanged { received, .. }
            | Self::SessionRenamed { received, .. }
            | Self::SessionWindowChanged { received, .. }
            | Self::SessionsChanged { received, .. }
            | Self::SubscriptionChanged { received, .. }
            | Self::UnlinkedWindowAdd { received, .. }
            | Self::UnlinkedWindowClose { received, .. }
            | Self::UnlinkedWindowRenamed { received, .. }
            | Self::WindowAdd { received, .. }
            | Self::WindowClose { received, .. }
            | Self::WindowPaneChanged { received, .. }
            | Self::WindowRenamed { received, .. }
            | Self::Unknown { received, .. } => return *received,
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "%{}", self.raw_name());
    }
}
