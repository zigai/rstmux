//! Interactive control mode (`-C` / `-CC`) connection, event streaming, and command dispatch.

pub mod codec;
pub(crate) mod dispatch;
pub mod events;
pub mod stream;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::command::{Command, CommandResult};
use crate::config::StartPolicy;
use crate::create::{Program, Size, build_program_args};
pub use events::Event;
pub use stream::{EventOptions, EventStream, RecvError, RecvTimeoutError};

use self::dispatch::Dispatcher;
use crate::error::{Error, Result};
use crate::handles::{Client, PaneId, SessionId};
use crate::server::Server;
use crate::wire::{literal_format, valid_string, valid_window_name};

/// Options configuring an interactive tmux control mode connection (`-C` / `-CC`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ControlOptions {
    /// Enables `%output` notifications containing terminal screen changes. Defaults to false.
    pub pane_output: bool,
    /// Requests `-CC` (control mode with echo disabled) instead of `-C`.
    pub no_echo: bool,
    /// Client flags passed via `-f` (e.g. "readonly", "waitexit").
    pub client_flags: Vec<String>,
}

/// Options for launching a new session attached directly to a control mode client.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ControlNewSessionOptions {
    /// Control connection settings.
    pub control: ControlOptions,
    /// Session name (`-s` flag).
    pub name: Option<String>,
    /// Initial window name (`-n` flag).
    pub window: Option<String>,
    /// Working directory (`-c` flag).
    pub dir: Option<PathBuf>,
    /// Initial process to execute.
    pub program: Option<Program>,
    /// Process environment overrides.
    pub env: Option<HashMap<String, String>>,
    /// Initial dimensions.
    pub size: Option<Size>,
    /// Session group to join, by exact group name or exact name of a member session.
    pub group: Option<String>,
    /// Attach if session already exists (`-A` flag).
    pub attach_if_exists: bool,
}

/// Manages an active, bidirectional tmux control mode client (`-C` / `-CC`).
///
/// Clones share one connection. Dropping the final clone requests background cleanup;
/// call [`Self::close`] to wait for completion and observe shutdown errors.
#[derive(Debug, Clone)]
pub struct ControlConnection {
    server: Server,
    dispatcher: Arc<Dispatcher>,
}

impl ControlConnection {
    /// Subscribes to event notifications matching the given options.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Closed`] if the connection has closed.
    pub fn events(&self, opts: EventOptions) -> Result<EventStream> {
        return self.dispatcher.subscribe(&opts);
    }

    /// Dispatches a tmux command over the persistent control wire and waits for its response.
    ///
    /// # Errors
    ///
    /// Returns an error if the connection closes, the command cannot be sent, or the
    /// control response is malformed or exceeds the configured limits.
    pub fn send_command(&self, cmd: &Command) -> Result<CommandResult> {
        return self.dispatcher.send_command(cmd);
    }

    /// Closes the control connection, cancels pending commands, and waits for worker cleanup.
    ///
    /// Returns a shutdown error if cleanup fails or does not finish within three seconds.
    ///
    /// Event streams disconnect after any queued events have been consumed,
    /// even while this connection or its clones remain alive.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ShutdownIncomplete`] if worker shutdown exceeds three seconds,
    /// or an I/O error if the worker panicked.
    pub fn close(&self) -> Result<()> {
        return self.dispatcher.close();
    }

    /// Reports whether the control connection has closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        return self.dispatcher.is_closed();
    }

    /// Subscribes to a format evaluation variable via `refresh-client -B`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for NUL in a format name or expression;
    /// returns a command or connection error if tmux rejects the request.
    pub fn watch_format(&self, name: &str, format: &str) -> Result<()> {
        if !valid_string(name) || !valid_string(format) {
            return Err(Error::InvalidArgument(
                "format name contains NUL".to_string(),
            ));
        }
        let spec = format!("{name}:%*:{format}");
        let cmd = Command::with_args("refresh-client", &["-B", &spec])?;
        self.send_command(&cmd)?;
        return Ok(());
    }

    /// Enables or disables pane output forwarding via `refresh-client -A`.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects the pane or the control connection closes.
    pub fn set_pane_output(&self, pane_id: &PaneId, enabled: bool) -> Result<()> {
        let state = if enabled { "on" } else { "off" };
        let spec = format!("{}:{state}", pane_id.as_str());
        let cmd = Command::with_args("refresh-client", &["-A", &spec])?;
        self.send_command(&cmd)?;
        return Ok(());
    }

    /// Identifies the client terminal associated with this control connection by matching process ID.
    ///
    /// # Errors
    ///
    /// Returns a query error if clients cannot be listed, or [`Error::NotFound`] if no
    /// matching client appears during the lookup.
    pub fn client(&self) -> Result<Client> {
        let child_pid = self.dispatcher.child_pid();
        for _ in 0..30 {
            let clients = self.server.clients()?;
            for c in clients {
                if c.pid == Some(child_pid) {
                    return c.handle(self.server.clone());
                }
            }

            thread::sleep(Duration::from_millis(15));
        }
        return Err(Error::NotFound(
            "control client terminal not found".to_string(),
        ));
    }
}

impl Server {
    /// Opens an interactive control mode connection attached to an existing session.
    ///
    /// # Errors
    ///
    /// Returns an error if the session cannot be attached, the control process
    /// cannot start, or its initial response cannot be decoded.
    pub fn open_control(
        &self,
        session: &SessionId,
        opts: ControlOptions,
    ) -> Result<ControlConnection> {
        let mut args = self.base_args(StartPolicy::ExistingOnly);
        if opts.no_echo {
            args.push("-CC".to_string());
        } else {
            args.push("-C".to_string());
        }

        args.push("attach-session".to_string());
        args.push("-t".to_string());
        args.push(session.as_str().to_string());

        if !opts.client_flags.is_empty() {
            args.push("-f".to_string());
            args.push(opts.client_flags.join(","));
        }
        return self.spawn_control_connection(&args);
    }

    /// Launches a new session attached directly to an interactive control mode connection.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid session or window options, a failed control
    /// process launch, or an invalid initial control response.
    pub fn open_control_new_session(
        &self,
        opts: ControlNewSessionOptions,
    ) -> Result<ControlConnection> {
        let mut args = self.base_args(StartPolicy::AllowStart);
        if opts.control.no_echo {
            args.push("-CC".to_string());
        } else {
            args.push("-C".to_string());
        }

        args.push("new-session".to_string());

        if let Some(name) = &opts.name {
            if !valid_string(name) || name.is_empty() || name.contains([':', '.', '\\']) {
                return Err(Error::InvalidArgument(format!(
                    "invalid session name: {name:?}"
                )));
            }
            args.push("-s".to_string());
            args.push(literal_format(name));
        }

        if let Some(win) = &opts.window {
            if !valid_window_name(win) {
                return Err(Error::InvalidArgument("invalid window name".to_string()));
            }
            args.push("-n".to_string());
            args.push(literal_format(win));
        }
        if let Some(size) = opts.size {
            if size.width == 0 || size.height == 0 {
                return Err(Error::InvalidArgument(
                    "size width and height must be positive".to_string(),
                ));
            }
            args.push("-x".to_string());
            args.push(size.width.to_string());
            args.push("-y".to_string());
            args.push(size.height.to_string());
        }
        if let Some(group) = &opts.group {
            args.push("-t".to_string());
            args.push(self.exact_group_target(group)?);
        }
        if opts.attach_if_exists {
            args.push("-A".to_string());
        }

        let prog_args = build_program_args(
            opts.dir.as_deref(),
            opts.env.as_ref(),
            None,
            opts.program.as_ref(),
        )?;
        args.extend(prog_args);

        return self.spawn_control_connection(&args);
    }

    fn spawn_control_connection(&self, args: &[String]) -> Result<ControlConnection> {
        let mut std_cmd = self.prepare_std_command(args);
        std_cmd.stdin(Stdio::piped());
        std_cmd.stdout(Stdio::piped());
        std_cmd.stderr(Stdio::piped());

        let child = std_cmd.spawn()?;
        let dispatcher = Dispatcher::spawn(child, self.limits())?;

        return Ok(ControlConnection {
            server: self.clone(),
            dispatcher,
        });
    }
}
