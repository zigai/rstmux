//! Subscription stream receiving control mode events.

use std::collections::VecDeque;
use std::error::Error as StdError;
use std::fmt;
use std::result::Result as StdResult;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

use crate::control::events::Event;
use crate::error::{Error, Result};
use crate::handles::PaneId;

/// Options configuring an event subscription stream.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventOptions {
    /// Maximum queued events; zero selects 256.
    pub max_count: usize,
    /// Maximum queued event bytes; zero selects 4 MiB.
    pub max_bytes: usize,
    /// Only filter notifications that carry a pane ID; other notifications are delivered.
    pub pane_id: Option<PaneId>,
}

impl EventOptions {
    pub(crate) fn validated_limits(&self) -> Result<(usize, usize)> {
        let count = if self.max_count == 0 {
            256
        } else {
            self.max_count
        };
        let bytes = if self.max_bytes == 0 {
            4 << 20
        } else {
            self.max_bytes
        };
        if count > 1 << 20 || bytes as u128 > 1_u128 << 40 {
            return Err(Error::InvalidArgument("event limits".to_string()));
        }
        return Ok((count, bytes));
    }
}

/// Error returned when receiving on an [`EventStream`] times out or disconnects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecvTimeoutError {
    /// No event arrived before the deadline.
    Timeout,
    /// The connection closed.
    Disconnected,
    /// The stream overflowed and lost events.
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
    /// The connection closed.
    Disconnected,
    /// The stream overflowed and lost events.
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

type Release = Box<dyn FnOnce() + Send>;

struct QueueState {
    events: VecDeque<(Event, usize)>,
    bytes: usize,
    terminal: Option<RecvError>,
    release: Option<Release>,
    releasing: bool,
}

struct Queue {
    state: Mutex<QueueState>,
    ready: Condvar,
    max_count: usize,
    max_bytes: usize,
}

impl fmt::Debug for Queue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return f.debug_struct("Queue").finish_non_exhaustive();
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        if let Some(release) = self.state.get_mut().release.take() {
            release();
        }
    }
}

/// Producer held by the dispatcher. It does not keep abandoned streams alive.
#[derive(Debug)]
pub(crate) struct EventSubscriber {
    queue: Weak<Queue>,
    pane_id: Option<PaneId>,
}

impl EventSubscriber {
    pub(crate) fn new(
        opts: &EventOptions,
        release: impl FnOnce() + Send + 'static,
    ) -> Result<(Self, EventStream)> {
        let (max_count, max_bytes) = opts.validated_limits()?;
        let queue = Arc::new(Queue {
            state: Mutex::new(QueueState {
                events: VecDeque::new(),
                bytes: 0,
                terminal: None,
                release: Some(Box::new(release)),
                releasing: false,
            }),
            ready: Condvar::new(),
            max_count,
            max_bytes,
        });
        return Ok((
            Self {
                queue: Arc::downgrade(&queue),
                pane_id: opts.pane_id.clone(),
            },
            EventStream { queue },
        ));
    }

    /// Returns false when this subscriber should be removed.
    pub(crate) fn deliver(&self, event: &Event) -> bool {
        let Some(queue) = self.queue.upgrade() else {
            return false;
        };
        if let (Some(filter), Some(pane)) = (&self.pane_id, event.pane_id())
            && filter != pane
        {
            return true;
        }
        let size = event.queued_bytes();

        let mut state = queue.state.lock();
        if state.terminal.is_some() {
            return false;
        }
        if state.events.len() >= queue.max_count
            || size > queue.max_bytes.saturating_sub(state.bytes)
        {
            let release = if state.events.is_empty() {
                state.release.take()
            } else {
                None
            };
            if let Some(release) = release {
                drop(state);

                release();

                let mut state = queue.state.lock();
                if state.terminal.is_none() {
                    state.terminal = Some(RecvError::EventsLost);
                }
                drop(state);
            } else {
                state.terminal = Some(RecvError::EventsLost);
                drop(state);
            }

            queue.ready.notify_all();
            return false;
        }
        state.events.push_back((event.clone(), size));
        state.bytes += size;
        drop(state);

        queue.ready.notify_one();
        return true;
    }
}

impl Drop for EventSubscriber {
    fn drop(&mut self) {
        let Some(queue) = self.queue.upgrade() else {
            return;
        };

        let mut state = queue.state.lock();

        let release = if state.events.is_empty() {
            state.release.take()
        } else {
            None
        };
        if let Some(release) = release {
            drop(state);

            release();

            let mut state = queue.state.lock();
            if state.terminal.is_none() {
                state.terminal = Some(RecvError::Disconnected);
            }
            drop(state);
        } else {
            if state.terminal.is_none() {
                state.terminal = Some(RecvError::Disconnected);
            }
            drop(state);
        }

        queue.ready.notify_all();
    }
}

/// A stream of control mode events. Clones are competing consumers of one queue.
#[derive(Debug, Clone)]
pub struct EventStream {
    queue: Arc<Queue>,
}

impl EventStream {
    /// Reports whether this stream overflowed.
    #[must_use]
    pub fn events_lost(&self) -> bool {
        let state = self.queue.state.lock();
        return !state.releasing && state.terminal == Some(RecvError::EventsLost);
    }

    fn receive(&self, timeout: Option<Duration>) -> StdResult<Event, RecvTimeoutError> {
        let start = Instant::now();

        let mut state = self.queue.state.lock();
        loop {
            if let Some((event, size)) = state.events.pop_front() {
                state.bytes -= size;
                let release = if state.events.is_empty() && state.terminal.is_some() {
                    let release = state.release.take();
                    if release.is_some() {
                        state.releasing = true;
                    }
                    release
                } else {
                    None
                };
                drop(state);

                if let Some(release) = release {
                    release();

                    let mut state = self.queue.state.lock();
                    state.releasing = false;
                    drop(state);

                    self.queue.ready.notify_all();
                }

                return Ok(event);
            }

            if let Some(error) = state.terminal
                && !state.releasing
            {
                return Err(match error {
                    RecvError::Disconnected => RecvTimeoutError::Disconnected,
                    RecvError::EventsLost => RecvTimeoutError::EventsLost,
                });
            }
            if let Some(timeout) = timeout {
                let remaining = timeout.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    return Err(RecvTimeoutError::Timeout);
                }
                self.queue.ready.wait_for(&mut state, remaining);
            } else {
                self.queue.ready.wait(&mut state);
            }
        }
    }

    /// Blocks for an event; queued events drain before a terminal error.
    ///
    /// # Errors
    /// Returns the reason the event stream ended.
    pub fn recv(&self) -> StdResult<Event, RecvError> {
        loop {
            match self.receive(None) {
                Ok(event) => return Ok(event),
                Err(RecvTimeoutError::EventsLost) => return Err(RecvError::EventsLost),
                Err(RecvTimeoutError::Disconnected) => return Err(RecvError::Disconnected),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Blocks until an event arrives or the timeout elapses.
    ///
    /// # Errors
    /// Returns timeout or the terminal reason after queued events drain.
    pub fn recv_timeout(&self, timeout: Duration) -> StdResult<Event, RecvTimeoutError> {
        return self.receive(Some(timeout));
    }

    /// Returns a blocking iterator over events.
    #[must_use]
    pub fn iter(&self) -> EventIter<'_> {
        return EventIter { stream: self };
    }
}

/// A borrowing blocking iterator over events.
pub struct EventIter<'stream> {
    stream: &'stream EventStream,
}

impl Iterator for EventIter<'_> {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        return self.stream.recv().ok();
    }
}

/// An owning blocking iterator over events.
#[derive(Debug)]
pub struct IntoIter {
    stream: EventStream,
}

impl Iterator for IntoIter {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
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

    fn into_iter(self) -> IntoIter {
        return IntoIter { stream: self };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::SystemTime;

    fn message(value: &str) -> Event {
        return Event::Message {
            message: value.into(),
            received: SystemTime::UNIX_EPOCH,
        };
    }

    #[test]
    fn overflow_drains_before_error_and_releases_after_final_read() {
        let releases = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&releases);
        let opts = EventOptions {
            max_count: 1,
            max_bytes: 1024,
            pane_id: None,
        };
        let (subscriber, stream) = EventSubscriber::new(&opts, move || {
            count.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        let other = stream.clone();
        assert!(subscriber.deliver(&message("first")));
        assert!(!subscriber.deliver(&message("second")));
        drop(subscriber);
        assert_eq!(releases.load(Ordering::SeqCst), 0);
        assert_eq!(other.recv().unwrap(), message("first"));
        assert_eq!(releases.load(Ordering::SeqCst), 1);
        assert_eq!(stream.recv(), Err(RecvError::EventsLost));
        assert_eq!(other.recv(), Err(RecvError::EventsLost));
        drop((stream, other));
        assert_eq!(releases.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn byte_limit_and_disconnect_preserve_queued_events() {
        let opts = EventOptions {
            max_count: 10,
            max_bytes: 80,
            pane_id: None,
        };
        let (subscriber, stream) = EventSubscriber::new(&opts, || {}).unwrap();
        assert!(subscriber.deliver(&message("a")));
        assert!(!subscriber.deliver(&message("too long")));
        drop(subscriber);
        assert_eq!(stream.recv().unwrap(), message("a"));
        assert_eq!(stream.recv(), Err(RecvError::EventsLost));

        let (subscriber, stream) = EventSubscriber::new(&EventOptions::default(), || {}).unwrap();
        assert!(subscriber.deliver(&message("retained")));
        drop(subscriber);

        assert_eq!(stream.recv().unwrap(), message("retained"));
        assert_eq!(stream.recv(), Err(RecvError::Disconnected));
    }

    #[test]
    fn limits_are_validated_and_clones_compete() {
        let invalid = EventOptions {
            max_count: (1 << 20) + 1,
            ..EventOptions::default()
        };
        assert!(matches!(
            EventSubscriber::new(&invalid, || {}),
            Err(Error::InvalidArgument(_))
        ));
        if let Ok(max_bytes) = usize::try_from((1_u64 << 40) + 1) {
            let invalid = EventOptions {
                max_bytes,
                ..EventOptions::default()
            };
            assert!(matches!(
                EventSubscriber::new(&invalid, || {}),
                Err(Error::InvalidArgument(_))
            ));
        }

        let (subscriber, first) = EventSubscriber::new(&EventOptions::default(), || {}).unwrap();
        let second = first.clone();
        assert!(subscriber.deliver(&message("one")));
        assert!(subscriber.deliver(&message("two")));
        drop(subscriber);
        assert_eq!(first.recv().unwrap(), message("one"));
        assert_eq!(second.recv().unwrap(), message("two"));
        assert_eq!(first.recv(), Err(RecvError::Disconnected));
        assert_eq!(second.recv(), Err(RecvError::Disconnected));
    }

    #[test]
    fn abandoned_clones_release_only_after_last_drop() {
        let releases = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&releases);
        let (subscriber, stream) = EventSubscriber::new(&EventOptions::default(), move || {
            count.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        let other = stream.clone();
        assert!(subscriber.deliver(&message("retained")));
        drop(stream);
        assert_eq!(releases.load(Ordering::SeqCst), 0);
        drop(other);
        assert_eq!(releases.load(Ordering::SeqCst), 1);
        assert!(!subscriber.deliver(&message("abandoned")));
    }

    #[test]
    fn releases_reservation_before_exposing_terminal_state() {
        let quota_lock = Arc::new(Mutex::new(()));
        let released = Arc::new(AtomicUsize::new(0));

        let lock_for_release = Arc::clone(&quota_lock);
        let released_for_closure = Arc::clone(&released);
        let opts = EventOptions {
            max_count: 1,
            max_bytes: 40,
            pane_id: None,
        };
        let (subscriber, stream) = EventSubscriber::new(&opts, move || {
            let _guard = lock_for_release.lock();

            released_for_closure.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();

        let guard = quota_lock.lock();
        let worker = thread::spawn(move || {
            // Single event exceeds max_bytes so queue is empty on overflow.
            assert!(!subscriber.deliver(&message(&"x".repeat(64))));
        });

        for _ in 0..50 {
            assert!(
                !stream.events_lost(),
                "terminal state published while quota lock was still held"
            );
            thread::sleep(Duration::from_millis(1));
        }

        drop(guard);

        worker.join().unwrap();
        assert_eq!(released.load(Ordering::SeqCst), 1);
        assert_eq!(stream.recv(), Err(RecvError::EventsLost));
    }
}
