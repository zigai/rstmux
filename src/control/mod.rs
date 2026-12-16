//! Interactive control mode (`-C` / `-CC`) connection, event streaming, and command dispatch.

pub mod codec;
pub(crate) mod dispatch;
pub mod events;
pub mod stream;

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, Stdio};
use std::str;
use std::sync::Arc;

use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::{StartPolicy, Utf8Mode};
use crate::create::{Program, Size, build_program_args};
pub use events::Event;
pub use stream::{EventOptions, EventStream, RecvError, RecvTimeoutError};

use self::dispatch::Dispatcher;
pub use crate::error::{ControlFailure, ControlFailureKind};
use crate::error::{Effect, Error, Outcome, Result};
use crate::executor::OperationBudget;
use crate::guard::{self, GuardScope, GuardSet, format_bytes};
use crate::handles::inner::Handle;
use crate::handles::{Client, Pane, PaneId, Session, SessionId, Window};
use crate::query::{CLIENT_FIELDS, QueryOptions, decode_clients};
use crate::records::{ClientInfo, ObservationOrigin};
use crate::server::{IDENTITY_FIELDS, ReplyMode, Server, ServerInfo};
use crate::version::parse_version;
use crate::wire::records::{parse_records_bytes, read_record_bytes_fields};
use crate::wire::{
    literal_format, record_format, valid_session_name, valid_string, valid_window_name,
};

/// Options configuring an interactive tmux control mode connection (`-C` / `-CC`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ControlOptions {
    /// Enables `%output` notifications for all panes. Defaults to false.
    ///
    /// Individual panes can be enabled with [`ControlConnection::set_pane_output`].
    pub pane_output: bool,
    /// Requests `-CC` (control mode with echo disabled) instead of `-C`.
    pub no_echo: bool,
    /// Client flags passed via `-f` (e.g. "readonly", "waitexit").
    pub client_flags: Vec<String>,
    /// Maximum queued requests (zero uses the default).
    pub queue_depth: usize,
    /// Maximum queued wire bytes (zero uses the default).
    pub queued_bytes: usize,
    /// Maximum individual control frame bytes (zero uses the default).
    pub frame_bytes: usize,
    /// Maximum event stream byte reservations (zero uses the default).
    pub event_bytes: usize,
    /// Maximum concurrent event streams (zero uses the default).
    pub max_streams: usize,
    /// UTF-8 mode override; default inherits the server configuration.
    pub utf8: Utf8Mode,
    /// Force 256 colors in addition to the configured default.
    pub colors_256: bool,
    /// Nonempty terminal features replace the configured list.
    pub terminal_features: Vec<String>,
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
    /// Native tmux environment entries for the created session.
    pub tmux_env: Option<HashMap<String, String>>,
    /// Initial dimensions.
    pub size: Option<Size>,
    /// Session group to join, by exact group name or exact name of a member session.
    pub group: Option<String>,
    /// Attach if session already exists (`-A` flag).
    pub attach_if_exists: bool,
}

/// Target of a format subscription.
#[derive(Debug, Clone, Copy)]
pub enum SubscriptionTarget<'target> {
    /// A specific pane.
    Pane(&'target Pane),
    /// A specific window.
    Window(&'target Window),
    /// Panes in a specific session.
    Session(&'target Session),
    /// All panes.
    AllPanes,
    /// All windows.
    AllWindows,
    /// The attached session.
    AttachedSession,
}

/// Per-pane output forwarding action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneOutputAction {
    /// Enable output.
    On,
    /// Disable output.
    Off,
    /// Pause output.
    Pause,
    /// Continue paused output.
    Continue,
}

/// One pane output forwarding change.
#[derive(Debug, Clone)]
pub struct PaneOutputSetting {
    /// Pane to modify.
    pub pane: Pane,
    /// Desired action.
    pub action: PaneOutputAction,
}

/// Manages an active, bidirectional tmux control mode client (`-C` / `-CC`).
///
/// Clones share one connection. Dropping the final clone requests background cleanup;
/// call [`Self::close`] to wait for completion and observe shutdown errors.
#[derive(Debug, Clone)]
pub struct ControlConnection {
    server: Server,
    dispatcher: Arc<Dispatcher>,
    info: ServerInfo,
    client_info: ClientInfo,
}

impl ControlConnection {
    /// Returns a typed server routed over this connection.
    #[must_use]
    pub fn server(&self) -> Server {
        return self.server.control_bound(
            Arc::clone(&self.dispatcher),
            self.info.clone(),
            self.client_info.clone(),
            true,
        );
    }

    /// Returns a subprocess server bound to this connection's lifetime and daemon.
    #[must_use]
    pub fn subprocess_server(&self) -> Server {
        return self.server.control_bound(
            Arc::clone(&self.dispatcher),
            self.info.clone(),
            self.client_info.clone(),
            false,
        );
    }

    /// Returns the client observation captured during startup.
    #[must_use]
    pub fn client_info(&self) -> Option<ClientInfo> {
        return Some(self.client_info.clone());
    }

    /// Waits for the owned client to exit and be reaped.
    ///
    /// # Errors
    /// Returns its terminal failure when the connection did not close normally.
    pub fn wait(&self) -> Result<()> {
        return self.dispatcher.wait();
    }

    /// Returns the bounded diagnostics emitted by the control client.
    #[must_use]
    pub fn stderr(&self) -> Vec<u8> {
        return self.dispatcher.stderr();
    }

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
        if cmd.name() != "refresh-client" && cmd.name() != "refresh" {
            return self.dispatcher.send_command(cmd);
        }
        if !cmd.args().iter().any(|arg| {
            return arg
                .as_text()
                .is_some_and(|text| return text.starts_with("-A") || text.starts_with("-f"));
        }) {
            return self.dispatcher.send_command(cmd);
        }
        let mut args = Vec::new();
        let mut settings = Vec::new();
        let mut iter = cmd.args().iter();
        while let Some(arg) = iter.next() {
            let text = arg.as_text().ok_or_else(|| {
                return Error::InvalidArgument("ambiguous refresh argument".to_string());
            })?;
            if text == "-A" {
                let value = iter
                    .next()
                    .and_then(|v| return v.as_text())
                    .ok_or_else(|| {
                        return Error::InvalidArgument("missing pane action".to_string());
                    })?;
                let (id, action) = value.split_once(':').ok_or_else(|| {
                    return Error::InvalidArgument("invalid pane action".to_string());
                })?;
                let action = match action {
                    "on" => PaneOutputAction::On,
                    "off" => PaneOutputAction::Off,
                    "pause" => PaneOutputAction::Pause,
                    "continue" => PaneOutputAction::Continue,
                    _ => return Err(Error::InvalidArgument("invalid pane action".to_string())),
                };
                let pane = Pane::from_handle(
                    Handle::new(self.server(), self.info.identity.clone()),
                    PaneId::new(id)?,
                );
                settings.push(PaneOutputSetting { pane, action });
            } else if text == "-f"
                || text == "-t"
                || matches!(text, "-D" | "-U" | "-L" | "-R" | "-C")
            {
                let value = iter
                    .next()
                    .and_then(|v| return v.as_text())
                    .ok_or_else(|| {
                        return Error::InvalidArgument("missing refresh argument".to_string());
                    })?;
                if text == "-t" && value != self.client_info.name.as_str() {
                    return Err(Error::InvalidArgument(
                        "ambiguous refresh client".to_string(),
                    ));
                }
                args.push(text.to_string());
                args.push(value.to_string());
            } else if matches!(text, "-S" | "-c" | "-l") {
                args.push(text.to_string());
            } else {
                return Err(Error::InvalidArgument(
                    "ambiguous refresh command".to_string(),
                ));
            }
        }

        return apply_output_policy(&self.server(), &self.dispatcher, args, &settings);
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

    pub(crate) fn generation(&self) -> u64 {
        return self.dispatcher.generation();
    }

    pub(crate) fn close_with_budget(&self, budget: &OperationBudget) -> Result<()> {
        return self.dispatcher.close_with_budget(budget);
    }

    pub(crate) fn cleanup_complete(&self) -> bool {
        return self.dispatcher.cleanup_complete();
    }

    pub(crate) fn ensure_live(&self) -> Result<()> {
        return self.dispatcher.ensure_live();
    }

    /// Subscribes to a format evaluation variable via `refresh-client -B`.
    ///
    /// Values are encoded on the wire so line breaks survive, and arrive decoded in
    /// [`Event::SubscriptionChanged`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for NUL in a format name or expression;
    /// returns a command or connection error if tmux rejects the request.
    pub fn watch_format(
        &self,
        name: &str,
        target: SubscriptionTarget<'_>,
        format: &str,
    ) -> Result<()> {
        validate_subscription_name(name)?;

        if !valid_string(format) {
            return Err(Error::InvalidArgument("format contains NUL".to_string()));
        }
        let server = self.server();
        let identity = &self.info.identity;
        let (spec, prefix, expression, session) = match target {
            SubscriptionTarget::Pane(pane) if pane.same_origin(&server, identity) => (
                pane.id().as_str(),
                codec::SUBSCRIPTION_VALUE_PREFIX.to_string(),
                format.to_string(),
                None,
            ),
            SubscriptionTarget::Window(window) if window.same_origin(&server, identity) => (
                window.id().as_str(),
                codec::SUBSCRIPTION_VALUE_PREFIX.to_string(),
                format.to_string(),
                None,
            ),
            SubscriptionTarget::Session(session) if session.same_origin(&server, identity) => {
                let id = session.id().as_str();
                let expr = format!(
                    "#{{S:#{{?#{{==:#{{session_id}},{id}}},#{{E:#{{l:}}{}}},}}}}",
                    format_bytes(format)
                );
                ("", format!("RSTMUX-SUB-SESSION-1:{id}:"), expr, Some(id))
            }
            SubscriptionTarget::AllPanes => (
                "%*",
                codec::SUBSCRIPTION_VALUE_PREFIX.to_string(),
                format.to_string(),
                None,
            ),
            SubscriptionTarget::AllWindows => (
                "@*",
                codec::SUBSCRIPTION_VALUE_PREFIX.to_string(),
                format.to_string(),
                None,
            ),
            SubscriptionTarget::AttachedSession => (
                "",
                codec::SUBSCRIPTION_VALUE_PREFIX.to_string(),
                format.to_string(),
                None,
            ),
            _ => {
                return Err(Error::InvalidHandle(
                    "foreign subscription target".to_string(),
                ));
            }
        };
        let spec = format!(
            "{name}:{spec}:{prefix}#{{s/%/%25/;s/\n/%0A/;s/\r/%0D/:#{{E:#{{l:}}{}}}}}",
            format_bytes(&expression)
        );

        let mut commands = Vec::new();

        if let Some(id) = session {
            commands.push(Command::with_args("has-session", &["-t", id])?);
        }
        commands.push(Command::with_args("refresh-client", &["-B", &spec])?);
        let wrapped = guard::wrap(&CommandSequence::new(commands), &GuardSet::new(identity))?;
        let budget = OperationBudget::new(server.limits())?;
        let mut result = server.run_dispatched(
            &CommandSequence::new(vec![wrapped]),
            RunOptions::default(),
            &budget,
            ReplyMode::Empty,
        )?;
        guard::unwrap(&mut result, GuardScope::Server)?;
        result.check_success("watch_format")?;
        return Ok(());
    }

    /// Removes a previously installed format subscription.
    ///
    /// # Errors
    /// Returns an error for an invalid name or a failed control request.
    pub fn unwatch_format(&self, name: &str) -> Result<()> {
        validate_subscription_name(name)?;
        let command = Command::with_args("refresh-client", &["-B", name])?;
        self.server().run_checked(&command, RunOptions::default())?;
        return Ok(());
    }

    /// Enables or disables pane output forwarding via `refresh-client -A`.
    ///
    /// Enabling a pane on a connection opened without [`ControlOptions::pane_output`]
    /// leaves output from every other pane suppressed.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects the pane or the control connection closes.
    pub fn set_pane_output(&self, pane: &Pane, enabled: bool) -> Result<()> {
        return self.set_pane_output_action(
            pane,
            if enabled {
                PaneOutputAction::On
            } else {
                PaneOutputAction::Off
            },
        );
    }

    /// Applies one pane output action.
    ///
    /// # Errors
    /// Returns an error for a foreign pane or a rejected control request.
    pub fn set_pane_output_action(&self, pane: &Pane, action: PaneOutputAction) -> Result<()> {
        return self.set_pane_output_actions(&[PaneOutputSetting {
            pane: pane.clone(),
            action,
        }]);
    }

    /// Applies pane output actions in order.
    ///
    /// # Errors
    /// Returns an error for an invalid target or a rejected control request.
    pub fn set_pane_output_actions(&self, settings: &[PaneOutputSetting]) -> Result<()> {
        if settings.is_empty() {
            return Ok(());
        }
        apply_output_policy(&self.server(), &self.dispatcher, Vec::new(), settings)?;
        return Ok(());
    }

    /// Identifies the client terminal associated with this control connection by matching process ID.
    ///
    /// # Errors
    ///
    /// Returns a query error if clients cannot be listed, or [`Error::NotFound`] if no
    /// matching client appears during the lookup.
    pub fn client(&self) -> Result<Client> {
        self.dispatcher.ensure_live()?;
        return self.client_info.handle(self.server());
    }
}

fn validate_subscription_name(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| return b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'@'))
    {
        return Err(Error::InvalidArgument(
            "invalid subscription name".to_string(),
        ));
    }
    return Ok(());
}

pub(crate) fn apply_output_policy(
    server: &Server,
    dispatcher: &Dispatcher,
    mut args: Vec<String>,
    settings: &[PaneOutputSetting],
) -> Result<CommandResult> {
    let identity = server.bound_identity().ok_or(Error::ServerChanged)?;
    for setting in settings {
        if !setting.pane.same_origin(server, identity) {
            return Err(Error::InvalidHandle("foreign output pane".to_string()));
        }
    }

    let _serial = dispatcher.output_change();
    let (old_native, old_selective, old_panes) = dispatcher.snapshot_output_policy();
    let mut native = old_native;
    let mut selective = old_selective;
    let mut panes = old_panes.clone();
    let budget = OperationBudget::new(server.limits())?;
    let mut commands = Vec::new();
    let initialize = native
        && settings
            .iter()
            .any(|s| return s.action == PaneOutputAction::On);
    if initialize {
        let listing =
            Command::with_args("list-panes", &["-a", "-F", &record_format(&["pane_id"])])?;
        let guarded = guard::wrap(
            &CommandSequence::new(vec![listing]),
            &GuardSet::new(identity),
        )?;
        let mut result = server.run_dispatched(
            &CommandSequence::new(vec![guarded]),
            RunOptions::default(),
            &budget,
            ReplyMode::Records,
        )?;
        guard::unwrap(&mut result, GuardScope::Server)?;
        result.check_success("list-panes")?;
        for row in parse_records_bytes(&result.stdout, 1)? {
            let Some(id) = row.first() else {
                return Err(Error::Protocol("missing pane id".to_string()));
            };
            let id = str::from_utf8(id)
                .map_err(|e| return Error::protocol_source("pane id is not UTF-8", e))?;
            commands.push(Command::with_args(
                "refresh-client",
                &["-A", &format!("{id}:off")],
            )?);
        }

        commands.push(Command::with_args("refresh-client", &["-f", "!no-output"])?);
        native = false;
        selective = true;
    }

    for setting in settings {
        let action = match setting.action {
            PaneOutputAction::On => {
                panes.insert(setting.pane.id().clone(), true);
                "on"
            }
            PaneOutputAction::Off => {
                panes.insert(setting.pane.id().clone(), false);
                "off"
            }
            PaneOutputAction::Pause => "pause",
            PaneOutputAction::Continue => "continue",
        };
        args.push("-A".to_string());
        args.push(format!("{}:{action}", setting.pane.id().as_str()));
    }

    for pair in args.windows(2) {
        if let [flag_name, flags] = pair
            && flag_name == "-f"
        {
            for flag in flags.split(',') {
                match flag {
                    "no-output" => native = true,
                    "!no-output" => native = false,
                    _ => {}
                }
            }
        }
    }
    commands.push(Command::with_args("refresh-client", &args)?);
    let guarded = guard::wrap(&CommandSequence::new(commands), &GuardSet::new(identity))?;
    let pairs: Vec<_> = panes.into_iter().collect();
    dispatcher.set_output_policy(&pairs, selective, native);
    let result = server
        .run_dispatched(
            &CommandSequence::new(vec![guarded]),
            RunOptions::default(),
            &budget,
            ReplyMode::Empty,
        )
        .and_then(|mut result| {
            guard::unwrap(&mut result, GuardScope::Server)?;
            result.check_success("refresh-client").map_err(|error| {
                return error.into_operation("refresh-client", Outcome::new(Effect::Unknown));
            })?;
            return Ok(result);
        });
    if result
        .as_ref()
        .is_err_and(|e| return e.effect() == Effect::NotSent)
    {
        let old_pairs: Vec<_> = old_panes.into_iter().collect();
        dispatcher.set_output_policy(&old_pairs, old_selective, old_native);
    }

    return result;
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
        let budget = OperationBudget::new(self.limits())?;
        return self.open_control_with_budget(session, opts, &budget, None);
    }

    pub(crate) fn open_control_with_budget(
        &self,
        session: &SessionId,
        opts: ControlOptions,
        budget: &OperationBudget,
        observer: Option<&dyn Fn(Arc<Dispatcher>)>,
    ) -> Result<ControlConnection> {
        self.ensure_control_openable()?;

        let opts = normalize_options(opts)?;
        let mut args = self.control_base_args(StartPolicy::ExistingOnly, &opts);

        if opts.no_echo {
            args.push("-CC".into());
        } else {
            args.push("-C".into());
        }

        args.push("attach-session".into());
        args.push("-t".into());
        args.push(session.as_str().into());

        let no_output = push_client_flags(&mut args, &opts);
        return self
            .spawn_control_connection(&args, no_output, &opts, false, false, budget, observer);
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
    ) -> Result<(ControlConnection, Session)> {
        self.ensure_control_openable()?;

        let control = normalize_options(opts.control.clone())?;
        let mut args = self.control_base_args(StartPolicy::AllowStart, &control);

        if opts.control.no_echo {
            args.push("-CC".into());
        } else {
            args.push("-C".into());
        }

        args.push("new-session".into());
        let no_output = push_client_flags(&mut args, &opts.control);
        args.push("-P".into());
        args.push("-F".into());
        args.push(record_format(&["session_id"]).into());

        if let Some(name) = &opts.name {
            if !valid_session_name(name) {
                return Err(Error::InvalidArgument(format!(
                    "invalid session name: {name:?}"
                )));
            }
            args.push("-s".into());
            args.push(literal_format(name).into());
        }

        if let Some(win) = &opts.window {
            if !valid_window_name(win) {
                return Err(Error::InvalidArgument("invalid window name".to_string()));
            }
            args.push("-n".into());
            args.push(literal_format(win).into());
        }
        if let Some(size) = opts.size {
            if size.width == 0 || size.height == 0 {
                return Err(Error::InvalidArgument(
                    "size width and height must be positive".to_string(),
                ));
            }
            args.push("-x".into());
            args.push(size.width.to_string().into());
            args.push("-y".into());
            args.push(size.height.to_string().into());
        }
        if let Some(group) = &opts.group {
            args.push("-t".into());
            args.push(self.exact_group_target(group)?.into());
        }
        if opts.attach_if_exists {
            args.push("-A".into());
        }

        let dir = self.resolve_optional_path(opts.dir.as_deref());
        let prog_args = build_program_args(
            dir.as_deref(),
            opts.env.as_ref(),
            opts.tmux_env.as_ref(),
            opts.program.as_ref(),
        )?;
        args.extend(
            prog_args
                .into_iter()
                .map(|arg| return arg.as_os_str().to_owned()),
        );

        let root_len = self
            .control_base_args(StartPolicy::AllowStart, &control)
            .len()
            + 1;
        let command_args = args.split_off(root_len);

        let mut command = Command::new("new-session")?;
        for value in command_args.into_iter().skip(1) {
            use std::os::unix::ffi::OsStringExt;
            match value.clone().into_string() {
                Ok(text) => {
                    command.arg(&text)?;
                }
                Err(_) => {
                    command.arg_path(PathBuf::from(OsString::from_vec(value.into_vec())))?;
                }
            }
        }

        let body = CommandSequence::new(vec![command]).to_command_text()?;
        let guard = Command::with_args(
            "if-shell",
            &[
                "-F",
                &guard::startup_condition(),
                &body,
                "display-message -p TRST-STARTUP-UNSUPPORTED",
            ],
        )?;

        args.extend(Command::new("start-server")?.wire_args());
        args.push(";".into());
        args.extend(guard.wire_args());
        let connection = self.spawn_control_connection(
            &args,
            no_output,
            &control,
            true,
            !opts.attach_if_exists,
            &OperationBudget::new(self.limits())?,
            None,
        )?;
        let session_id = connection.client_info.session_id.clone().ok_or_else(|| {
            return Error::Protocol("startup client missing session".to_string());
        })?;
        let session = Session::from_handle(
            Handle::new(connection.server(), connection.info.identity.clone()),
            session_id,
        );
        return Ok((connection, session));
    }

    fn spawn_control_connection(
        &self,
        args: &[OsString],
        no_output: bool,
        opts: &ControlOptions,
        creating_session: bool,
        confirms_creation: bool,
        budget: &OperationBudget,
        observer: Option<&dyn Fn(Arc<Dispatcher>)>,
    ) -> Result<ControlConnection> {
        budget.charge_input(self.control_argv_bytes(args)?)?;
        let mut std_cmd = self.prepare_std_command(args);
        let pty = if opts.no_echo {
            Some(prepare_pty(&mut std_cmd)?)
        } else {
            std_cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
            None
        };
        std_cmd.stderr(Stdio::piped());
        let child = std_cmd.spawn().map_err(Error::Io)?;
        drop(std_cmd);

        let mut fields = IDENTITY_FIELDS.to_vec();
        fields.extend(CLIENT_FIELDS);
        let bootstrap = Command::with_args("list-clients", &["-F", &record_format(&fields)])?;
        let dispatcher = Dispatcher::spawn_with(
            child,
            self.limits(),
            no_output,
            opts.queue_depth,
            opts.queued_bytes,
            opts.frame_bytes,
            creating_session,
            confirms_creation,
            bootstrap,
            pty,
            observer,
            budget,
        )
        .map_err(|error| {
            // tmux can reject an attach before control framing starts. Preserve
            // its native diagnostic and classify the same exact absence prefixes
            // used by subprocess execution rather than reporting a generic exit.
            if !matches!(error, Error::Cleanup { .. })
                && let Some(failure) = error.control_failure()
                && let ControlFailureKind::ProcessExited { code, .. } = failure.kind()
            {
                let result = CommandResult {
                    stdout: Vec::new(),
                    stderr: failure.stderr().to_vec(),
                    exit_code: *code,
                };
                if let Err(classified) = result.check_success("control startup")
                    && matches!(
                        classified.root_cause(),
                        Error::NoServer | Error::NotFound(_)
                    )
                {
                    return classified
                        .into_operation("control startup", Outcome::new(Effect::Rejected));
                }
            }
            if error.outcome().is_some() {
                return error;
            }
            let effect = if matches!(
                error.root_cause(),
                Error::Unsupported(_)
                    | Error::NotFound(_)
                    | Error::AlreadyExists(_)
                    | Error::CommandFailed
                    | Error::TransportUnsupported(_)
            ) {
                Effect::Rejected
            } else {
                Effect::Unknown
            };
            return error.into_operation("control startup", Outcome::new(effect));
        })?;
        dispatcher.configure_events(opts.event_bytes, opts.max_streams);
        let decoded = (|| {
            let output = dispatcher.bootstrap_output();
            let mut input = output.as_slice();
            let mut row = read_record_bytes_fields(&mut input, output.len())?;

            if !input.is_empty() {
                return Err(Error::Protocol(
                    "startup expected one client record".to_string(),
                ));
            }
            if row.len() == IDENTITY_FIELDS.len() {
                let expected = self.verified_identity(&row)?;
                let filter = format!("#{{==:#{{client_pid}},{}}}", dispatcher.child_pid());
                let lookup = Command::with_args(
                    "list-clients",
                    &["-f", &filter, "-F", &record_format(&fields)],
                )?;
                let result = self.run_with_budget(
                    &lookup,
                    RunOptions {
                        start: StartPolicy::ExistingOnly,
                        input: None,
                    },
                    budget,
                )?;
                result.check_success("list-clients")?;
                let mut lookup_input = result.stdout.as_slice();
                row = read_record_bytes_fields(&mut lookup_input, result.stdout.len())?;

                if !lookup_input.is_empty()
                    || row.len() != fields.len()
                    || self.verified_identity(row.get(..IDENTITY_FIELDS.len()).ok_or_else(
                        || {
                            return Error::Protocol("invalid startup client lookup".to_string());
                        },
                    )?)? != expected
                {
                    return Err(Error::Protocol("invalid startup client lookup".to_string()));
                }
            }
            if row.len() != fields.len() {
                return Err(Error::Protocol("invalid startup client record".to_string()));
            }
            let (identity_fields, client_fields) =
                row.split_at_checked(IDENTITY_FIELDS.len()).ok_or_else(|| {
                    return Error::Protocol("invalid startup client record".to_string());
                })?;
            let identity = self.verified_identity(identity_fields)?;

            if identity.socket_path != self.endpoint().socket_path() {
                return Err(Error::ServerChanged);
            }
            let info = ServerInfo {
                version: parse_version(&identity.version),
                identity: identity.clone(),
                raw: identity_fields.to_vec(),
            };
            let origin = ObservationOrigin {
                identity,
                endpoint: self.endpoint().clone(),
                generation: Some(dispatcher.generation()),
            };
            let mut clients = decode_clients(
                &origin,
                vec![client_fields.to_vec()],
                &QueryOptions::default(),
            )?;
            let client_info = clients
                .pop()
                .ok_or_else(|| return Error::Protocol("startup missing client".to_string()))?;
            if creating_session && client_info.session_id.is_none() {
                return Err(Error::Protocol(
                    "startup client missing session".to_string(),
                ));
            }
            if let Some(created) = dispatcher.created_session()
                && client_info.session_id.as_ref() != Some(&created)
            {
                return Err(Error::Protocol(
                    "startup client session mismatch".to_string(),
                ));
            }
            if client_info.pid != Some(dispatcher.child_pid()) || !client_info.control {
                return Err(Error::Protocol(
                    "startup client identity mismatch".to_string(),
                ));
            }
            return Ok((info, client_info));
        })();
        let (info, client_info) = match decoded {
            Ok(value) => value,
            Err(error) => {
                let error = error.into_operation("control startup", dispatcher.startup_outcome());
                return match dispatcher.close() {
                    Ok(()) => Err(error),
                    Err(cleanup) => Err(Error::Cleanup {
                        primary: Box::new(error),
                        cleanup: Box::new(cleanup),
                    }),
                };
            }
        };
        return Ok(ControlConnection {
            server: self.clone(),
            dispatcher,
            info,
            client_info,
        });
    }
}

pub(crate) fn normalize_options(mut opts: ControlOptions) -> Result<ControlOptions> {
    let byte_max = 1_u64 << 40;
    if opts.queue_depth > (1 << 20)
        || opts.max_streams > (1 << 16)
        || [opts.queued_bytes, opts.frame_bytes, opts.event_bytes]
            .into_iter()
            .any(|v| return v as u64 > byte_max)
    {
        return Err(Error::InvalidArgument("invalid control limits".to_string()));
    }
    for flag in &opts.client_flags {
        let value = flag.strip_prefix('!').unwrap_or(flag);
        let valid = matches!(
            value,
            "ignore-size"
                | "no-output"
                | "read-only"
                | "active-pane"
                | "no-detach-on-destroy"
                | "wait-exit"
                | "new-layouts"
                | "pause-after"
        ) || value
            .strip_prefix("pause-after=")
            .is_some_and(|number| return number.parse::<isize>().is_ok_and(|n| return n >= 0));
        if !valid {
            return Err(Error::InvalidArgument("invalid client flag".to_string()));
        }
    }

    for feature in &opts.terminal_features {
        if feature.is_empty()
            || !valid_string(feature)
            || feature.contains([' ', '\t', '\r', '\n', ','])
        {
            return Err(Error::InvalidArgument(
                "invalid terminal feature".to_string(),
            ));
        }
    }

    if opts.queue_depth == 0 {
        opts.queue_depth = 64;
    }

    if opts.queued_bytes == 0 {
        opts.queued_bytes = 8 * 1024 * 1024;
    }

    if opts.frame_bytes == 0 {
        opts.frame_bytes = 4 * 1024 * 1024;
    }

    if opts.event_bytes == 0 {
        opts.event_bytes = 32 * 1024 * 1024;
    }

    if opts.max_streams == 0 {
        opts.max_streams = 8;
    }
    return Ok(opts);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn prepare_pty(command: &mut ProcessCommand) -> Result<(File, File)> {
    use rustix::fs::{Mode, OFlags, open};
    use rustix::pty::{grantpt, ptsname, unlockpt};
    use rustix::termios::{
        LocalModes, OptionalActions, Winsize, tcgetattr, tcsetattr, tcsetwinsize,
    };
    let master = open(
        "/dev/ptmx",
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| return Error::Io(e.into()))?;
    grantpt(&master).map_err(|e| return Error::Io(e.into()))?;
    unlockpt(&master).map_err(|e| return Error::Io(e.into()))?;
    let name = ptsname(&master, Vec::new()).map_err(|e| return Error::Io(e.into()))?;
    let path = OsStr::from_bytes(name.to_bytes());
    let slave = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(Error::Io)?;
    tcsetwinsize(
        &slave,
        Winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )
    .map_err(|e| return Error::Io(e.into()))?;
    let mut settings = tcgetattr(&slave).map_err(|e| return Error::Io(e.into()))?;
    settings
        .local_modes
        .remove(LocalModes::ECHO | LocalModes::ECHONL);
    #[cfg(target_os = "macos")]
    settings
        .set_speed(rustix::termios::speed::B4800)
        .map_err(|e| Error::Io(e.into()))?;
    tcsetattr(&slave, OptionalActions::Now, &settings).map_err(|e| return Error::Io(e.into()))?;
    command
        .stdin(Stdio::from(slave.try_clone().map_err(Error::Io)?))
        .stdout(Stdio::from(slave));

    let read = File::from(master);
    let write = read.try_clone().map_err(Error::Io)?;
    return Ok((read, write));
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn prepare_pty(_: &mut ProcessCommand) -> Result<(File, File)> {
    return Err(Error::TransportUnsupported(
        "-CC requires a supported PTY".to_string(),
    ));
}

// Returns whether tmux starts the client with pane output suppressed.
fn push_client_flags(args: &mut Vec<OsString>, opts: &ControlOptions) -> bool {
    let mut no_output = !opts.pane_output;

    for flag in &opts.client_flags {
        match flag.as_str() {
            "no-output" => no_output = true,
            "!no-output" => no_output = false,
            _ => {}
        }
    }

    let mut flags = vec!["ignore-size".to_string()];
    if !opts.pane_output {
        flags.push("no-output".to_string());
    }
    flags.extend(opts.client_flags.iter().cloned());
    if !flags.is_empty() {
        args.push("-f".into());
        args.push(flags.join(",").into());
    }

    return no_output;
}
