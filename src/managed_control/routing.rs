use std::ptr;

use crate::capture::PaneCapture;
use crate::control::ControlConnection;
use crate::error::{ControlFailureKind, Effect, Error, Result};
use crate::executor::OperationBudget;
use crate::handles::Pane;
use crate::input::CaptureOptions;
use crate::read::{EnvironmentReadTarget, OptionReadTarget, ReadRequest, ReadResult};

use super::ManagedControl;

fn needs_subprocess(request: &ReadRequest) -> bool {
    return !request.server_user_options.is_empty()
        || !request.global_session_options.is_empty()
        || !request.options.is_empty()
        || !request.option_lists.is_empty()
        || !request.environments.is_empty();
}

fn target_generation(target: &OptionReadTarget) -> Option<u64> {
    match target {
        OptionReadTarget::Session(handle) => return handle.server().observation_generation(),
        OptionReadTarget::Window(handle) => return handle.server().observation_generation(),
        OptionReadTarget::Pane(handle) => return handle.server().observation_generation(),
        OptionReadTarget::Server
        | OptionReadTarget::GlobalSession
        | OptionReadTarget::GlobalWindow => return None,
    }
}

fn has_generation(request: &ReadRequest, generation: Option<u64>) -> bool {
    let Some(generation) = generation else {
        return false;
    };
    return request
        .options
        .iter()
        .any(|option| return target_generation(&option.target) == Some(generation))
        || request
            .option_lists
            .iter()
            .any(|listing| return target_generation(&listing.target) == Some(generation))
        || request
            .environments
            .iter()
            .any(|environment| match &environment.target {
                EnvironmentReadTarget::Global => return false,
                EnvironmentReadTarget::Session(handle) => {
                    return handle.server().observation_generation() == Some(generation);
                }
            });
}

fn clean_exit(error: &Error) -> bool {
    return error.control_failure().is_some_and(|failure| {
        return matches!(failure.kind(), ControlFailureKind::SessionExited { .. });
    });
}

fn same_terminal_failure(error: &Error, connection: &ControlConnection) -> bool {
    let Some(cause) = error.control_failure() else {
        return false;
    };
    match connection.server().check_lifetime() {
        Err(current) => {
            return current
                .control_failure()
                .is_some_and(|other| return ptr::eq(cause, other));
        }
        Ok(()) => return false,
    }
}

impl ManagedControl {
    /// Reads records over control, or options and environments over subprocess transport.
    ///
    /// A cleanly exited session is reattached once for a read; mutations are never replayed.
    ///
    /// # Errors
    /// Returns attachment, validation, transport, or read failures.
    pub fn read(&self, request: ReadRequest) -> Result<ReadResult> {
        let budget = OperationBudget::new(self.base.limits())?;
        let _registration = self.register_operation(&budget)?;

        if needs_subprocess(&request) {
            return self.read_subprocess(request, &budget);
        }
        let mut retried = false;

        loop {
            self.ensure_open()?;
            let connection = match self.connection_with_budget(&budget) {
                Ok(connection) => connection,
                Err(error) if error.is_not_found() => {
                    return self.base.read_with_budget(request, &budget);
                }
                Err(error) if !retried && clean_exit(&error) => {
                    let Some(connection) = self.active_connection()? else {
                        return Err(error);
                    };
                    if !same_terminal_failure(&error, &connection) {
                        return Err(error);
                    }
                    self.retire_connection(&connection, &budget)?;

                    retried = true;
                    continue;
                }
                Err(error) => return Err(error),
            };
            match connection
                .server()
                .read_with_budget(request.clone(), &budget)
            {
                Err(error) if !retried && clean_exit(&error) => {
                    self.retire_connection(&connection, &budget)?;

                    retried = true;
                }
                result => return result,
            }
        }
    }

    fn read_subprocess(
        &self,
        request: ReadRequest,
        budget: &OperationBudget,
    ) -> Result<ReadResult> {
        let active = self.active_connection()?;
        let server = active.as_ref().map_or_else(
            || return self.base.clone(),
            ControlConnection::subprocess_server,
        );
        match server.read_with_budget(request.clone(), budget) {
            Err(error)
                if error.effect() == Effect::NotSent
                    && clean_exit(&error)
                    && !has_generation(&request, server.observation_generation()) =>
            {
                let Some(connection) = active else {
                    return Err(error);
                };
                self.retire_connection(&connection, budget)?;
                self.ensure_open()?;
                return self.base.read_with_budget(request, budget);
            }
            result => return result,
        }
    }

    /// Captures panes through the explicit subprocess route without retrying capture.
    ///
    /// # Errors
    /// Returns validation, lifetime, capture, or resource failures.
    pub fn capture_panes(&self, panes: &[Pane], opts: CaptureOptions) -> Result<Vec<PaneCapture>> {
        let budget = OperationBudget::new(self.base.limits())?;
        let _registration = self.register_operation(&budget)?;
        let server = self.subprocess_server_with_budget(&budget)?;
        return server.capture_panes_with_budget(panes, opts, &budget);
    }
}
