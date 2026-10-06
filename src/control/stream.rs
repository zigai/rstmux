//! Subscription stream receiving control mode events.

use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossbeam_channel::Receiver;

use crate::control::events::Event;
use crate::handles::PaneId;

/// Options configuring an event subscription stream.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventOptions {
    /// Bounded event queue capacity. Defaults to 256.
    ///
    /// A stream whose queue is full when an event arrives is disconnected instead of
    /// blocking the connection: queued events remain readable, then receives report
    /// [`RecvError::EventsLost`].
    pub capacity: usize,
    /// Only deliver events for this pane when an event carries a pane ID.
    /// Notifications without a pane ID, including session, window, exit, and
    /// unknown notifications, are always delivered. `None` delivers all events.
    pub pane_id: Option<PaneId>,
}

/// Error returned when receiving on an [`EventStream`] times out or disconnects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecvTimeoutError {
    /// No event was received within the specified timeout.
    Timeout,
    /// The event channel disconnected.
    Disconnected,
    /// The stream fell behind, overflowed its capacity, and was disconnected.
    EventsLost,
}

impl fmt::Display for RecvTimeoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => return write!(f, "timed out waiting for event"),
            Self::Disconnected => return write!(f, "event channel disconnected"),
            Self::EventsLost => return write!(f, "event stream overflowed and lost events"),
        }
    }
}

impl StdError for RecvTimeoutError {}

/// Error returned when receiving on an [`EventStream`] fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecvError {
    /// The event channel disconnected.
    Disconnected,
    /// The stream fell behind, overflowed its capacity, and was disconnected.
    EventsLost,
}

impl fmt::Display for RecvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disconnected => return write!(f, "event channel disconnected"),
            Self::EventsLost => return write!(f, "event stream overflowed and lost events"),
        }
    }
}

impl StdError for RecvError {}

/// A stream receiving tmux control mode events from a [`crate::control::ControlConnection`].
///
/// Cloning this stream creates competing consumers on the same underlying channel,
/// rather than independent subscriptions.
#[derive(Debug, Clone)]
pub struct EventStream {
    receiver: Receiver<Event>,
    lost: Arc<AtomicBool>,
}

impl EventStream {
    #[must_use]
    pub(crate) const fn new(receiver: Receiver<Event>, lost: Arc<AtomicBool>) -> Self {
        return Self { receiver, lost };
    }

    /// Reports whether this stream was disconnected because it overflowed.
    #[must_use]
    pub fn events_lost(&self) -> bool {
        return self.lost.load(Ordering::SeqCst);
    }

    /// Blocks until an event is received.
    ///
    /// Returns [`RecvError::EventsLost`] once queued events are drained after an overflow,
    /// or [`RecvError::Disconnected`] when the connection closed.
    ///
    /// # Errors
    ///
    /// Returns [`RecvError::EventsLost`] after an overflow or [`RecvError::Disconnected`]
    /// after the channel disconnects.
    pub fn recv(&self) -> Result<Event, RecvError> {
        return match self.receiver.recv() {
            Ok(event) => Ok(event),
            Err(crossbeam_channel::RecvError) if self.events_lost() => Err(RecvError::EventsLost),
            Err(crossbeam_channel::RecvError) => Err(RecvError::Disconnected),
        };
    }

    /// Blocks until an event is received or the timeout elapses.
    ///
    /// Returns `Err(RecvTimeoutError::Timeout)` on timeout, or
    /// `Err(RecvTimeoutError::Disconnected)` if the channel disconnects.
    ///
    /// # Errors
    ///
    /// Returns [`RecvTimeoutError::Timeout`] if no event arrives before the deadline,
    /// [`RecvTimeoutError::EventsLost`] after an overflow, or
    /// [`RecvTimeoutError::Disconnected`] when the channel closes.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Event, RecvTimeoutError> {
        match self.receiver.recv_timeout(timeout) {
            Ok(event) => return Ok(event),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                return Err(RecvTimeoutError::Timeout);
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                if self.events_lost() {
                    return Err(RecvTimeoutError::EventsLost);
                }
                return Err(RecvTimeoutError::Disconnected);
            }
        }
    }

    /// Returns a blocking iterator over events received by this stream.
    #[must_use]
    pub fn iter(&self) -> EventIter<'_> {
        return EventIter { stream: self };
    }
}

/// A blocking iterator over events from an [`EventStream`].
pub struct EventIter<'stream> {
    stream: &'stream EventStream,
}

impl<'stream> Iterator for EventIter<'stream> {
    type Item = Event;

    fn next(&mut self) -> Option<Self::Item> {
        return self.stream.recv().ok();
    }
}

/// An owning blocking iterator over events from an [`EventStream`].
#[derive(Debug)]
pub struct IntoIter {
    stream: EventStream,
}

impl Iterator for IntoIter {
    type Item = Event;

    fn next(&mut self) -> Option<Self::Item> {
        return self.stream.recv().ok();
    }
}

impl<'stream> IntoIterator for &'stream EventStream {
    type Item = Event;
    type IntoIter = EventIter<'stream>;

    fn into_iter(self) -> Self::IntoIter {
        return self.iter();
    }
}

impl IntoIterator for EventStream {
    type Item = Event;
    type IntoIter = IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        return IntoIter { stream: self };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;
    use std::time::SystemTime;

    fn make_test_event(msg: &str) -> Event {
        return Event::ConfigError {
            error: msg.to_string(),
            received: SystemTime::now(),
        };
    }

    #[test]
    fn test_recv_success_and_disconnect() {
        let (tx, rx) = unbounded();
        let stream = EventStream::new(rx, Arc::default());

        tx.send(make_test_event("hello")).unwrap();

        let ev = stream.recv().unwrap();
        match ev {
            Event::ConfigError { error, .. } => assert_eq!(error, "hello"),
            _ => panic!("unexpected event variant"),
        }

        drop(tx);
        assert_eq!(stream.recv(), Err(RecvError::Disconnected));
    }

    #[test]
    fn test_recv_timeout() {
        let (tx, rx) = unbounded();
        let stream = EventStream::new(rx, Arc::default());

        // Timeout on empty channel
        let err = stream.recv_timeout(Duration::from_millis(10)).unwrap_err();
        assert_eq!(err, RecvTimeoutError::Timeout);

        // Success when event is present
        tx.send(make_test_event("timed-event")).unwrap();

        let ev = stream.recv_timeout(Duration::from_millis(50)).unwrap();
        match ev {
            Event::ConfigError { error, .. } => assert_eq!(error, "timed-event"),
            _ => panic!("unexpected event variant"),
        }

        // Disconnected
        drop(tx);

        let err = stream.recv_timeout(Duration::from_millis(10)).unwrap_err();
        assert_eq!(err, RecvTimeoutError::Disconnected);
    }

    #[test]
    fn test_borrowing_iterator() {
        let (tx, rx) = unbounded();
        let stream = EventStream::new(rx, Arc::default());

        tx.send(make_test_event("1")).unwrap();
        tx.send(make_test_event("2")).unwrap();
        drop(tx);

        let mut it = stream.iter();
        let ev1 = it.next().unwrap();
        match ev1 {
            Event::ConfigError { error, .. } => assert_eq!(error, "1"),
            _ => panic!("unexpected event variant"),
        }

        let ev2 = it.next().unwrap();
        match ev2 {
            Event::ConfigError { error, .. } => assert_eq!(error, "2"),
            _ => panic!("unexpected event variant"),
        }

        assert!(it.next().is_none());

        // IntoIterator for &EventStream
        let (tx2, rx2) = unbounded();
        let stream2 = EventStream::new(rx2, Arc::default());

        tx2.send(make_test_event("ref_iter")).unwrap();
        drop(tx2);
        assert_eq!((&stream2).into_iter().count(), 1);
    }

    #[test]
    fn test_into_iterator() {
        let (tx, rx) = unbounded();
        let stream = EventStream::new(rx, Arc::default());

        tx.send(make_test_event("owned_1")).unwrap();
        tx.send(make_test_event("owned_2")).unwrap();
        drop(tx);

        let events: Vec<Event> = stream.into_iter().collect();
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn test_competing_consumers_on_clone() {
        let (tx, rx) = unbounded();
        let stream1 = EventStream::new(rx, Arc::default());
        let stream2 = stream1.clone();

        tx.send(make_test_event("first")).unwrap();
        tx.send(make_test_event("second")).unwrap();
        drop(tx);

        // One of the streams gets the first event, the other gets the second (competing consumers)
        let ev1 = stream1.recv().unwrap();
        let ev2 = stream2.recv().unwrap();
        let mut errors = vec![];
        if let Event::ConfigError { error, .. } = ev1 {
            errors.push(error);
        }
        if let Event::ConfigError { error, .. } = ev2 {
            errors.push(error);
        }
        assert_eq!(errors, vec!["first", "second"]);

        // Both are now disconnected
        assert_eq!(stream1.recv(), Err(RecvError::Disconnected));
        assert_eq!(stream2.recv(), Err(RecvError::Disconnected));
    }

    #[test]
    fn test_error_display_and_trait() {
        assert_eq!(
            RecvTimeoutError::Timeout.to_string(),
            "timed out waiting for event"
        );
        assert_eq!(
            RecvTimeoutError::Disconnected.to_string(),
            "event channel disconnected"
        );
        assert_eq!(
            RecvError::Disconnected.to_string(),
            "event channel disconnected"
        );

        let err: &dyn StdError = &RecvTimeoutError::Timeout;
        assert!(err.source().is_none());

        let err: &dyn StdError = &RecvError::Disconnected;
        assert!(err.source().is_none());
    }

    #[test]
    fn test_event_options_pane_id() {
        let opts = EventOptions {
            capacity: 100,
            pane_id: Some(PaneId::new("%1").unwrap()),
        };
        assert_eq!(opts.capacity, 100);
        assert!(opts.pane_id.is_some());
    }
}
