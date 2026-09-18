//! Subscription stream receiving control mode events.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use crate::control::events::Event;
use crate::error::Result;
use crate::handles::PaneID;

/// Options configuring an event subscription stream.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventOptions {
    /// Bounded event queue capacity. Defaults to 256.
    pub capacity: usize,
    /// Optionally filter events to a specific target pane.
    pub pane_id: Option<PaneID>,
}

/// A stream receiving tmux control mode events from a [`crate::control::ControlConnection`].
#[derive(Debug)]
pub struct EventStream {
    receiver: Receiver<Event>,
}

impl EventStream {
    #[must_use]
    pub(crate) const fn new(receiver: Receiver<Event>) -> Self {
        return Self { receiver };
    }

    /// Blocks until the next event is available.
    ///
    /// Returns `Ok(Some(event))` on an event, or `Ok(None)` if the connection was closed.
    pub fn next_event(&self) -> Result<Option<Event>> {
        match self.receiver.recv() {
            Ok(event) => return Ok(Some(event)),
            Err(_) => return Ok(None),
        }
    }

    /// Blocks until the next event is available or the timeout elapses.
    pub fn next_event_timeout(&self, timeout: Duration) -> Result<Option<Event>> {
        match self.receiver.recv_timeout(timeout) {
            Ok(event) => return Ok(Some(event)),
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}
