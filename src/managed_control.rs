//! Lazy, explicitly routed control connections with bounded recovery.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

use crate::control::dispatch::Dispatcher;
use crate::control::{ControlConnection, ControlOptions, normalize_options};
use crate::error::{Error, Result};
use crate::executor::OperationBudget;
use crate::handles::SessionId;
use crate::query::QueryOptions;
use crate::read::ReadRequest;
use crate::server::Server;

mod routing;

/// Settings for a lazily attached managed control client.
#[derive(Debug, Clone, Default)]
pub struct ManagedControlOptions {
    /// Settings for each newly attached client.
    pub control: ControlOptions,
    /// Session to try before the daemon's session-list order.
    pub preferred_session: Option<SessionId>,
}

/// Owns at most one control client and never transparently replays mutations.
#[derive(Debug, Clone)]
pub struct ManagedControl {
    pub(super) base: Server,
    options: ManagedControlOptions,
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct State {
    closed: bool,
    attaching: bool,
    retiring: bool,
    connection: Option<ControlConnection>,
    startup: Option<Arc<Dispatcher>>,
    operations: Vec<(u64, OperationBudget)>,
    next_operation: u64,
}

pub(super) struct OperationRegistration<'manager> {
    manager: &'manager ManagedControl,
    id: u64,
}

impl Drop for OperationRegistration<'_> {
    fn drop(&mut self) {
        let mut state = self.manager.shared.state.lock();
        state.operations.retain(|(id, _)| return *id != self.id);
        self.manager.shared.changed.notify_all();
    }
}

impl Server {
    /// Creates a lazy manager without contacting the daemon.
    ///
    /// # Errors
    /// Rejects invalid control options or an already bound server.
    pub fn managed_control(&self, mut options: ManagedControlOptions) -> Result<ManagedControl> {
        self.ensure_control_openable()?;

        options.control = normalize_options(options.control)?;
        return Ok(ManagedControl {
            base: self.clone(),
            options,
            shared: Arc::new(Shared::default()),
        });
    }
}

impl ManagedControl {
    pub(super) fn register_operation(
        &self,
        budget: &OperationBudget,
    ) -> Result<OperationRegistration<'_>> {
        let mut state = self.shared.state.lock();
        if state.closed {
            return Err(Error::Closed);
        }
        let id = state.next_operation;
        state.next_operation = state.next_operation.wrapping_add(1);
        state.operations.push((id, budget.clone()));

        return Ok(OperationRegistration { manager: self, id });
    }

    pub(super) fn ensure_open(&self) -> Result<()> {
        if self.shared.state.lock().closed {
            return Err(Error::Closed);
        }
        return Ok(());
    }

    pub(super) fn active_connection(&self) -> Result<Option<ControlConnection>> {
        let state = self.shared.state.lock();
        if state.closed {
            return Err(Error::Closed);
        }
        return Ok(state.connection.clone());
    }

    /// Attaches on first use and returns the generation-bound connection.
    ///
    /// # Errors
    /// Returns attachment, timeout, or shutdown errors.
    pub fn connection(&self) -> Result<ControlConnection> {
        let budget = OperationBudget::new(self.base.limits())?;
        let _registration = self.register_operation(&budget)?;
        return self.connection_with_budget(&budget);
    }

    /// Returns a typed server pinned to the current connection generation.
    ///
    /// # Errors
    /// Returns attachment, timeout, or shutdown errors.
    pub fn server(&self) -> Result<Server> {
        return Ok(self.connection()?.server());
    }

    /// Returns a subprocess route without forcing a control attachment.
    ///
    /// # Errors
    /// Returns an error after the manager is closed.
    pub fn subprocess_server(&self) -> Result<Server> {
        let budget = OperationBudget::new(self.base.limits())?;
        let _registration = self.register_operation(&budget)?;
        return self.subprocess_server_with_budget(&budget);
    }

    pub(super) fn subprocess_server_with_budget(&self, budget: &OperationBudget) -> Result<Server> {
        budget.remaining()?;
        return Ok(self.active_connection()?.map_or_else(
            || return self.base.clone(),
            |connection| return connection.subprocess_server(),
        ));
    }

    pub(super) fn connection_with_budget(
        &self,
        budget: &OperationBudget,
    ) -> Result<ControlConnection> {
        loop {
            let mut state = self.shared.state.lock();
            if state.closed {
                return Err(Error::Closed);
            }
            budget.remaining()?;
            if state.attaching || state.retiring {
                let remaining = budget.remaining()?;
                self.shared
                    .changed
                    .wait_for(&mut state, remaining.min(Duration::from_millis(20)));
                continue;
            }
            if let Some(connection) = &state.connection {
                let connection = connection.clone();

                drop(state);

                connection.ensure_live()?;
                return Ok(connection);
            }

            state.attaching = true;
            let leftover = state.startup.clone();
            drop(state);

            let result = leftover.map_or_else(
                || return self.attach(budget),
                |dispatcher| {
                    let cleanup = dispatcher.close_with_budget(budget);
                    if dispatcher.cleanup_complete() {
                        self.shared.state.lock().startup = None;
                        return self.attach(budget);
                    }
                    return cleanup.and(Err(Error::ShutdownIncomplete));
                },
            );
            let mut state = self.shared.state.lock();
            state.attaching = false;
            if let Ok(connection) = &result {
                state.startup = None;
                state.connection = Some(connection.clone());
            } else if state
                .startup
                .as_ref()
                .is_some_and(|d| return d.cleanup_complete())
            {
                state.startup = None;
            }

            let closed = state.closed;

            self.shared.changed.notify_all();

            drop(state);

            if closed {
                return Err(Error::Closed);
            }
            return result;
        }
    }

    fn attach(&self, budget: &OperationBudget) -> Result<ControlConnection> {
        let observer = |dispatcher: Arc<Dispatcher>| {
            self.shared.state.lock().startup = Some(dispatcher);
        };
        let open = |session: &SessionId| {
            return self.base.open_control_with_budget(
                session,
                self.options.control.clone(),
                budget,
                Some(&observer),
            );
        };
        if let Some(preferred) = &self.options.preferred_session {
            match open(preferred) {
                Ok(connection) => return Ok(connection),
                Err(error) if matches!(error.root_cause(), Error::NotFound(_)) => {
                    let mut state = self.shared.state.lock();
                    if state
                        .startup
                        .as_ref()
                        .is_some_and(|d| return !d.cleanup_complete())
                    {
                        return Err(error);
                    }
                    state.startup = None;
                }
                Err(error) => return Err(error),
            }
        }
        let result = self.base.read_with_budget(
            ReadRequest {
                sessions: Some(QueryOptions::default()),
                ..ReadRequest::default()
            },
            budget,
        )?;
        for session in result.sessions.unwrap_or_default() {
            if self.options.preferred_session.as_ref() == Some(&session.id) {
                continue;
            }
            match open(&session.id) {
                Ok(connection) => return Ok(connection),
                Err(error) if matches!(error.root_cause(), Error::NotFound(_)) => {
                    let mut state = self.shared.state.lock();
                    if state
                        .startup
                        .as_ref()
                        .is_some_and(|d| return !d.cleanup_complete())
                    {
                        return Err(error);
                    }
                    state.startup = None;
                }
                Err(error) => return Err(error),
            }
        }
        return Err(Error::NotFound("no sessions".to_string()));
    }

    pub(super) fn retire_connection(
        &self,
        connection: &ControlConnection,
        budget: &OperationBudget,
    ) -> Result<()> {
        loop {
            let mut state = self.shared.state.lock();
            if state.closed {
                return Err(Error::Closed);
            }
            if state.attaching || state.retiring {
                let remaining = budget.remaining()?;
                self.shared
                    .changed
                    .wait_for(&mut state, remaining.min(Duration::from_millis(20)));
                continue;
            }

            if !state
                .connection
                .as_ref()
                .is_some_and(|active| return active.generation() == connection.generation())
            {
                return Ok(());
            }
            state.retiring = true;
            drop(state);

            let result = connection.close_with_budget(budget);
            let complete = connection.cleanup_complete();
            let mut state = self.shared.state.lock();
            state.retiring = false;

            if complete {
                state.connection = None;
            }

            self.shared.changed.notify_all();

            if state.closed {
                return Err(Error::Closed);
            }
            if complete {
                return Ok(());
            }
            return result.and(Err(Error::ShutdownIncomplete));
        }
    }

    /// Permanently closes the manager and waits for owned client cleanup.
    ///
    /// # Errors
    /// Returns a cleanup error if the client has not been reaped.
    pub fn close(&self) -> Result<()> {
        let budget =
            OperationBudget::until(self.base.limits(), Instant::now() + Duration::from_secs(5))?;
        let mut state = self.shared.state.lock();
        state.closed = true;

        for (_, operation) in &state.operations {
            operation.cancel();
        }

        self.shared.changed.notify_all();
        while state.attaching || state.retiring {
            let remaining = budget.remaining().map_err(|source| {
                return Error::Cleanup {
                    primary: Box::new(Error::ShutdownIncomplete),
                    cleanup: Box::new(source),
                };
            })?;
            self.shared
                .changed
                .wait_for(&mut state, remaining.min(Duration::from_millis(20)));
        }

        let connection = state.connection.clone();
        let startup = state.startup.clone();
        drop(state);

        let mut result = Ok(());

        if let Some(connection) = connection {
            result = connection.close_with_budget(&budget);
            if connection.cleanup_complete() {
                self.shared.state.lock().connection = None;
            } else {
                result = Err(Error::ShutdownIncomplete);
            }
        }

        if let Some(dispatcher) = startup {
            let mut cleanup = dispatcher.close_with_budget(&budget);

            if dispatcher.cleanup_complete() {
                self.shared.state.lock().startup = None;
            } else {
                cleanup = Err(Error::ShutdownIncomplete);
            }

            if result.is_ok() {
                result = cleanup;
            }
        }

        return result;
    }
}
