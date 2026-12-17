//! Primary tmux server endpoint handle and execution dispatcher.

use rustix::fs::{Access, AtFlags, CWD, accessat};
use std::collections::HashMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{Error as IoError, ErrorKind};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as StdCommand, Stdio};
use std::sync::Arc;
use std::time::Instant;

use rustix::io::Errno;
use rustix::process::{Pid, Signal, getuid, kill_process};

use crate::clients::RefreshOptions;
use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::{Config, Endpoint, Limits, LogLevel, Socket, StartPolicy, Utf8Mode};
use crate::control::dispatch::Dispatcher;
use crate::control::{self, ControlOptions};
use crate::current::parse_environment;
use crate::error::{Effect, Error, Outcome, Result};
use crate::executor::{OperationBudget, Runner};
use crate::guard;
use crate::handles::ClientName;
use crate::records::ClientInfo;
use crate::version::{Version, parse_version};
use crate::wire::records::read_record_bytes_fields;
use crate::wire::{parse_field, record_format};

/// Format fields identifying a daemon instance, in [`Server::verified_identity`] order.
pub(crate) const IDENTITY_FIELDS: [&str; 5] = [
    "pid",
    "start_time",
    "socket_path",
    "version",
    "t:input-buffer-size",
];

/// Reports whether operations execute via independent subprocess calls or a persistent control wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Transport {
    /// Independent short-lived subprocess invocations (default).
    #[default]
    Subprocess,
    /// Persistent bidirectional control mode client (`-C` / `-CC`).
    Control,
}

/// Describes library execution capability support under the active transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "represents 1:1 native tmux capabilities"
)]
pub struct TransportSupport {
    /// Whether raw command execution is supported.
    pub raw_commands: bool,
    /// Whether scalar property reads are supported.
    pub scalar_reads: bool,
    /// Whether screen capture is supported.
    pub capture: bool,
    /// Whether binary standard input is supported.
    pub binary_input: bool,
    /// Whether interactive UI dialogs (menus/popups) are supported.
    pub interactive_ui: bool,
    /// Whether terminal attachment is supported.
    pub terminal_attach: bool,
}

/// Verified runtime identity of a running tmux daemon process.
#[derive(Debug, Clone)]
pub struct ServerIdentity {
    /// Process ID of the tmux server daemon.
    pub pid: u32,
    /// Server daemon start time in epoch seconds.
    pub start_time: i64,
    /// Canonical socket path reported by tmux.
    pub socket_path: PathBuf,
    /// Tmux server version string.
    pub version: String,
}

impl PartialEq for ServerIdentity {
    fn eq(&self, other: &Self) -> bool {
        return self.pid == other.pid
            && self.start_time == other.start_time
            && self.socket_path == other.socket_path;
    }
}

impl Eq for ServerIdentity {}

impl Hash for ServerIdentity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.pid.hash(state);
        self.start_time.hash(state);
        self.socket_path.hash(state);
    }
}

/// Verified runtime identity and reported version of a probed tmux daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    /// Verified server identity.
    pub identity: ServerIdentity,
    /// Reported tmux version.
    pub version: Version,
    /// Raw record fields returned by the probe query.
    pub raw: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplyMode {
    Empty,
    Records,
    Mutation,
    Raw,
}

#[derive(Debug)]
enum ServerTransport {
    Subprocess,
    Control(Arc<Dispatcher>),
}

#[derive(Debug)]
struct ServerInner {
    config: Config,
    endpoint: Endpoint,
    runner: Arc<Runner>,
    bound: Option<ServerIdentity>,
    transport: ServerTransport,
    lifetime: Option<Arc<Dispatcher>>,
    cached_info: Option<ServerInfo>,
    cached_client: Option<ClientInfo>,
}

/// An explicitly configured tmux server endpoint handle.
///
/// Subprocess operations are concurrency-safe and throttled by [`Limits::concurrent`].
#[derive(Debug, Clone)]
pub struct Server {
    inner: Arc<ServerInner>,
}

impl fmt::Display for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        return write!(f, "Server({})", self.inner.endpoint);
    }
}

impl Server {
    /// Validates and freezes configuration into an immutable [`Server`] handle.
    ///
    /// This method does NOT spawn a process or contact a daemon.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if the configured socket, path, or terminal features are invalid.
    pub fn new(mut config: Config) -> Result<Self> {
        config.validate()?;
        let mut env_map = config
            .env
            .take()
            .unwrap_or_else(|| return env::vars_os().collect());
        config.env = Some(env_map.clone());
        config.validate()?;

        let cwd = resolve_cwd(&config)?;
        let endpoint = resolve_endpoint_with(&config, &env_map, &cwd)?;
        if matches!(&endpoint.socket, Some(Socket::Name(_)) | None) {
            env_map.insert(
                OsString::from("TMUX_TMPDIR"),
                endpoint.temp_dir.clone().into_os_string(),
            );
        }

        let binary = resolve_binary(&config.binary, &env_map, &cwd)?;
        config.env = Some(env_map);
        config.binary.clone_from(&binary);
        config.dir = Some(cwd.clone());
        if let Some(file) = &mut config.config_file {
            *file = absolute_path(file, &cwd);
        }

        let runner = Arc::new(Runner::new(
            binary,
            config.env.clone(),
            Some(cwd),
            config.limits,
        ));

        return Ok(Self {
            inner: Arc::new(ServerInner {
                config,
                endpoint,
                runner,
                bound: None,
                transport: ServerTransport::Subprocess,
                lifetime: None,
                cached_info: None,
                cached_client: None,
            }),
        });
    }

    /// Returns an immutable copy of the socket endpoint parameters.
    #[must_use]
    pub fn endpoint(&self) -> &Endpoint {
        return &self.inner.endpoint;
    }

    pub(crate) fn observation_generation(&self) -> Option<u64> {
        return match &self.inner.transport {
            ServerTransport::Control(dispatcher) => Some(dispatcher.generation()),
            ServerTransport::Subprocess => {
                self.inner.lifetime.as_ref().map(|d| return d.generation())
            }
        };
    }

    pub(crate) fn control_client_pid(&self) -> Option<u32> {
        return match &self.inner.transport {
            ServerTransport::Control(dispatcher) => Some(dispatcher.child_pid()),
            ServerTransport::Subprocess => None,
        };
    }

    pub(crate) fn control_bound(
        &self,
        dispatcher: Arc<Dispatcher>,
        info: ServerInfo,
        client: ClientInfo,
        direct: bool,
    ) -> Self {
        return Self {
            inner: Arc::new(ServerInner {
                config: self.inner.config.clone(),
                endpoint: self.inner.endpoint.clone(),
                runner: Arc::clone(&self.inner.runner),
                bound: Some(info.identity.clone()),
                transport: if direct {
                    ServerTransport::Control(Arc::clone(&dispatcher))
                } else {
                    ServerTransport::Subprocess
                },
                lifetime: Some(dispatcher),
                cached_info: Some(info),
                cached_client: Some(client),
            }),
        };
    }

    pub(crate) fn ensure_control_openable(&self) -> Result<()> {
        if self.inner.bound.is_some()
            || self.inner.lifetime.is_some()
            || matches!(self.inner.transport, ServerTransport::Control(_))
        {
            return Err(Error::TransportUnsupported(
                "opening control on a bound server".to_string(),
            ));
        }
        return Ok(());
    }

    fn ensure_subprocess(&self) -> Result<()> {
        if matches!(self.inner.transport, ServerTransport::Control(_)) {
            return Err(Error::TransportUnsupported(
                "raw subprocess operation on control transport".to_string(),
            ));
        }
        if let Some(dispatcher) = &self.inner.lifetime {
            dispatcher.ensure_live()?;
        }
        return Ok(());
    }

    pub(crate) fn spawn_typed(&self, cmd: &Command) -> Result<(Child, Arc<Runner>)> {
        self.ensure_subprocess()?;

        let sequence = CommandSequence::new(vec![cmd.clone()]);
        let guarded = match &self.inner.bound {
            Some(bound) => guard::wrap(&sequence, &guard::GuardSet::new(bound))?,
            None => guard::wrap_version(&sequence)?,
        };
        let mut args = self.base_args(StartPolicy::ExistingOnly);
        args.extend(CommandSequence::new(vec![guarded]).to_wire_args());
        let mut process = self.inner.runner.prepare(&args);
        process.stdin(Stdio::null());
        process.stdout(Stdio::piped());
        process.stderr(Stdio::piped());
        let child = process.spawn().map_err(Error::Io)?;
        return Ok((child, Arc::clone(&self.inner.runner)));
    }

    pub(crate) fn check_lifetime(&self) -> Result<()> {
        if let Some(dispatcher) = &self.inner.lifetime {
            dispatcher.ensure_live()?;
        }
        return Ok(());
    }

    pub(crate) fn refresh_client(
        &self,
        name: &ClientName,
        opts: &RefreshOptions,
    ) -> Result<Option<()>> {
        let ServerTransport::Control(dispatcher) = &self.inner.transport else {
            return Ok(None);
        };
        if self
            .inner
            .cached_client
            .as_ref()
            .is_none_or(|client| return &client.name != name)
        {
            return Ok(None);
        }
        let mut args = vec!["-t".to_string(), name.as_str().to_string()];
        if opts.status {
            args.push("-S".to_string());
        }
        if opts.cursor {
            args.push("-c".to_string());
        }
        if opts.clipboard {
            args.push("-l".to_string());
        }
        for (flag, value) in [
            ("-D", opts.scroll_down),
            ("-U", opts.scroll_up),
            ("-L", opts.scroll_left),
            ("-R", opts.scroll_right),
        ] {
            if let Some(value) = value {
                args.push(flag.to_string());
                args.push(value.to_string());
            }
        }

        if let Some(size) = opts.size {
            if size.width == 0 || size.height == 0 {
                return Err(Error::InvalidArgument(
                    "size width and height must be positive".to_string(),
                ));
            }
            args.push("-C".to_string());
            args.push(format!("{}x{}", size.width, size.height));
        }

        if !opts.flags.is_empty() {
            args.push("-f".to_string());
            args.push(opts.flags.join(","));
        }
        control::apply_output_policy(self, dispatcher, args, &opts.pane_actions)?;
        return Ok(Some(()));
    }

    pub(crate) fn run_dispatched(
        &self,
        seq: &CommandSequence,
        opts: RunOptions,
        budget: &OperationBudget,
        mode: ReplyMode,
    ) -> Result<CommandResult> {
        match &self.inner.transport {
            ServerTransport::Control(dispatcher) => {
                if opts.input.is_some() || mode == ReplyMode::Raw {
                    return Err(Error::TransportUnsupported(
                        "raw output or binary input on control transport".to_string(),
                    ));
                }
                if mode != ReplyMode::Mutation {
                    return dispatcher.execute(seq, budget);
                }
                // tmux permits commands nested in if-shell even for a
                // read-only client. Check its current flag in the same tmux
                // command queue as the mutation, rather than relying on the
                // startup observation, which can subsequently change.
                let mut random = [0_u8; 16];
                getrandom::fill(&mut random)
                    .map_err(|error| return Error::protocol_source("random marker", error))?;
                let marker = format!(
                    "TRST-READONLY-{}",
                    random
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                );
                let pid = dispatcher.child_pid();
                let condition = format!(
                    "#{{L:#{{?#{{&&:#{{==:#{{client_pid}},{pid}}},#{{client_readonly}}}},1,}}}}"
                );
                let reject =
                    Command::with_args("display-message", &["-p", &marker])?.to_control_line()?;
                let command = Command::with_args(
                    "if-shell",
                    &["-F", &condition, &reject, &seq.to_command_text()?],
                )?;
                let result = dispatcher.execute(&CommandSequence::new(vec![command]), budget)?;
                if result.stdout == format!("{marker}\n").as_bytes() {
                    return Err(
                        Error::TransportUnsupported("client is read-only".to_string())
                            .into_operation("control mutation", Outcome::new(Effect::NotSent)),
                    );
                }
                return Ok(result);
            }
            ServerTransport::Subprocess => {
                self.ensure_subprocess()?;
                let mut args = self.base_args(opts.start);
                args.extend(seq.to_wire_args());
                return self
                    .inner
                    .runner
                    .execute_with_budget(&args, opts.input.as_deref(), budget)
                    .map_err(|error| return error.relabel_command("sequence"));
            }
        }
    }

    /// Returns the active resource limits governing this server's operations.
    #[must_use]
    pub fn limits(&self) -> Limits {
        return self.inner.config.limits;
    }

    pub(crate) fn frozen_config(&self) -> &Config {
        return &self.inner.config;
    }

    pub(crate) fn resolve_path(&self, path: &Path) -> PathBuf {
        if path.as_os_str().is_empty() || path.is_absolute() {
            return path.to_path_buf();
        }
        return self
            .inner
            .config
            .dir
            .as_deref()
            .map_or_else(|| return path.to_path_buf(), |dir| return dir.join(path));
    }

    pub(crate) fn resolve_optional_path(&self, path: Option<&Path>) -> Option<PathBuf> {
        return path.map(|path| return self.resolve_path(path));
    }

    /// Reports the active execution transport.
    #[must_use]
    pub fn transport(&self) -> Transport {
        return match &self.inner.transport {
            ServerTransport::Subprocess => Transport::Subprocess,
            ServerTransport::Control(_) => Transport::Control,
        };
    }

    /// Reports transport restrictions without contacting tmux.
    #[must_use]
    pub fn support(&self) -> TransportSupport {
        let subprocess = self.transport() == Transport::Subprocess;
        return TransportSupport {
            raw_commands: subprocess,
            scalar_reads: subprocess,
            capture: subprocess,
            binary_input: subprocess,
            interactive_ui: subprocess,
            terminal_attach: subprocess,
        };
    }

    /// Returns the bound server identity, if this handle is bound to a specific daemon instance.
    #[must_use]
    pub fn bound_identity(&self) -> Option<&ServerIdentity> {
        return self.inner.bound.as_ref();
    }

    /// Creates an auxiliary server handle bound to the given server identity.
    #[must_use]
    pub fn with_bound_identity(&self, identity: ServerIdentity) -> Self {
        return Self {
            inner: Arc::new(ServerInner {
                config: self.inner.config.clone(),
                endpoint: self.inner.endpoint.clone(),
                runner: Arc::clone(&self.inner.runner),
                bound: Some(identity),
                transport: match &self.inner.transport {
                    ServerTransport::Subprocess => ServerTransport::Subprocess,
                    ServerTransport::Control(d) => ServerTransport::Control(Arc::clone(d)),
                },
                lifetime: self.inner.lifetime.clone(),
                cached_info: self.inner.cached_info.clone(),
                cached_client: self.inner.cached_client.clone(),
            }),
        };
    }

    /// Returns the base command-line flags prepended to all tmux invocations.
    #[must_use]
    pub fn base_args(&self, policy: StartPolicy) -> Vec<OsString> {
        let mut args = Vec::new();

        if self.inner.config.utf8 != Utf8Mode::Omit {
            args.push("-u".into());
        }

        if self.inner.config.colors_256 {
            args.push("-2".into());
        }

        if self.inner.config.login_shell {
            args.push("-l".into());
        }

        match self.inner.config.log_level {
            LogLevel::Verbose => args.push("-v".into()),
            LogLevel::Debug => args.push("-vv".into()),
            LogLevel::None => {}
        }

        if !self.inner.config.terminal_features.is_empty() {
            args.push("-T".into());
            args.push(self.inner.config.terminal_features.join(",").into());
        }

        if policy == StartPolicy::ExistingOnly || self.inner.bound.is_some() {
            args.push("-N".into());
        }

        match &self.inner.endpoint.socket {
            Some(Socket::Path(path)) => {
                args.push("-S".into());
                args.push(path.as_os_str().to_owned());
            }
            Some(Socket::Name(name)) => {
                args.push("-L".into());
                args.push(name.into());
            }
            None => {}
        }

        if let Some(file) = &self.inner.config.config_file {
            args.push("-f".into());
            args.push(file.as_os_str().to_owned());
        }

        return args;
    }

    pub(crate) fn control_base_args(
        &self,
        policy: StartPolicy,
        opts: &ControlOptions,
    ) -> Vec<OsString> {
        let mut config = self.inner.config.clone();

        if opts.utf8 != Utf8Mode::Default {
            config.utf8 = opts.utf8;
        }

        if opts.colors_256 {
            config.colors_256 = true;
        }

        if !opts.terminal_features.is_empty() {
            config.terminal_features.clone_from(&opts.terminal_features);
        }
        let server = Self {
            inner: Arc::new(ServerInner {
                config,
                endpoint: self.inner.endpoint.clone(),
                runner: Arc::clone(&self.inner.runner),
                bound: self.inner.bound.clone(),
                transport: ServerTransport::Subprocess,
                lifetime: None,
                cached_info: None,
                cached_client: None,
            }),
        };
        return server.base_args(policy);
    }

    pub(crate) fn control_argv_bytes(&self, args: &[OsString]) -> Result<usize> {
        return args.iter().try_fold(
            self.inner.config.binary.as_os_str().as_bytes().len(),
            |total, arg| {
                return total
                    .checked_add(arg.as_os_str().as_bytes().len())
                    .ok_or(Error::InputLimit);
            },
        );
    }

    /// Executes a single raw tmux command with default run options.
    ///
    /// A nonzero exit status is returned in [`CommandResult::exit_code`], not as an error.
    ///
    /// # Errors
    ///
    /// Returns an error if the tmux process cannot start, times out, or exceeds the configured I/O limits.
    pub fn run(&self, cmd: &Command) -> Result<CommandResult> {
        return self.run_with(cmd, RunOptions::default());
    }

    /// Executes a single raw tmux command with explicit run options.
    ///
    /// A nonzero exit status is returned in [`CommandResult::exit_code`], not as an error.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid command input, process launch or I/O failure, timeout, or an exceeded byte limit.
    pub fn run_with(&self, cmd: &Command, opts: RunOptions) -> Result<CommandResult> {
        return self
            .run_sequence_with(&CommandSequence::new(vec![cmd.clone()]), opts)
            .map_err(|error| return error.relabel_command(cmd.name()));
    }

    pub(crate) fn run_with_budget(
        &self,
        cmd: &Command,
        opts: RunOptions,
        budget: &OperationBudget,
    ) -> Result<CommandResult> {
        self.ensure_subprocess()?;
        let mut args = self.base_args(opts.start);
        args.extend(cmd.wire_args());
        return self
            .inner
            .runner
            .execute_with_budget(&args, opts.input.as_deref(), budget)
            .map_err(|error| return error.relabel_command(cmd.name()));
    }

    pub(crate) fn run_checked(&self, cmd: &Command, opts: RunOptions) -> Result<CommandResult> {
        let result = self.run_typed(cmd, opts)?;
        result.check_success(cmd.name())?;
        return Ok(result);
    }

    /// Runs a typed operation's command, returning nonzero exits in the result.
    ///
    /// On a bound server the command is guarded so it only runs on the bound daemon;
    /// raw [`Self::run_with`] stays endpoint-relative.
    pub(crate) fn run_typed(&self, cmd: &Command, opts: RunOptions) -> Result<CommandResult> {
        return self.run_typed_with(cmd, opts, None);
    }

    pub(crate) fn run_typed_read(&self, cmd: &Command, opts: RunOptions) -> Result<CommandResult> {
        let budget = OperationBudget::new(self.limits())?;
        return self.run_typed_budget_mode(cmd, opts, &budget, ReplyMode::Records);
    }

    pub(crate) fn run_typed_until(
        &self,
        cmd: &Command,
        opts: RunOptions,
        deadline: Instant,
    ) -> Result<CommandResult> {
        return self.run_typed_with(cmd, opts, Some(deadline));
    }

    pub(crate) fn run_typed_budget(
        &self,
        cmd: &Command,
        opts: RunOptions,
        budget: &OperationBudget,
    ) -> Result<CommandResult> {
        return self.run_typed_budget_mode(cmd, opts, budget, ReplyMode::Mutation);
    }

    fn run_typed_budget_mode(
        &self,
        cmd: &Command,
        opts: RunOptions,
        budget: &OperationBudget,
        mode: ReplyMode,
    ) -> Result<CommandResult> {
        let sequence = CommandSequence::new(vec![cmd.clone()]);
        let guarded = match &self.inner.bound {
            Some(bound) => guard::wrap(&sequence, &guard::GuardSet::new(bound))?,
            None => guard::wrap_version(&sequence)?,
        };
        let mut result = self
            .run_dispatched(&CommandSequence::new(vec![guarded]), opts, budget, mode)
            .map_err(|error| return error.relabel_command(cmd.name()))?;
        guard::unwrap(&mut result, guard::GuardScope::Server)?;
        return Ok(result);
    }

    fn run_typed_with(
        &self,
        cmd: &Command,
        opts: RunOptions,
        deadline: Option<Instant>,
    ) -> Result<CommandResult> {
        let budget = match deadline {
            Some(deadline) => OperationBudget::until(self.limits(), deadline)?,
            None => OperationBudget::new(self.limits())?,
        };
        return self.run_typed_budget(cmd, opts, &budget);
    }

    /// Executes a sequence of raw tmux commands with default run options.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization fails, tmux cannot start, or the command exceeds the timeout or I/O limits.
    pub fn run_sequence(&self, seq: &CommandSequence) -> Result<CommandResult> {
        return self.run_sequence_with(seq, RunOptions::default());
    }

    /// Executes a sequence of raw tmux commands with explicit run options.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid sequence input, serialization failure, process failure, timeout, or exceeded I/O limits.
    pub fn run_sequence_with(
        &self,
        seq: &CommandSequence,
        opts: RunOptions,
    ) -> Result<CommandResult> {
        self.ensure_subprocess()?;
        let mut full_args = self.base_args(opts.start);
        if self.inner.lifetime.is_some() {
            let identity = self.inner.bound.as_ref().ok_or(Error::ServerChanged)?;
            let guarded = guard::wrap(seq, &guard::GuardSet::new(identity))?;
            full_args.extend(guarded.wire_args());
            let mut result = self
                .inner
                .runner
                .execute(&full_args, opts.input.as_deref())
                .map_err(|error| return error.relabel_command("sequence"))?;
            guard::unwrap(&mut result, guard::GuardScope::Server)?;
            return Ok(result);
        }

        full_args.extend(seq.to_wire_args());

        return self
            .inner
            .runner
            .execute(&full_args, opts.input.as_deref())
            .map_err(|error| return error.relabel_command("sequence"));
    }

    /// Verifies communication with the daemon and returns its runtime identity.
    ///
    /// Requires an active running daemon and fails with [`Error::NoServer`] if none is listening.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoServer`] if no daemon is listening, or an error for a failed query or malformed identity record.
    pub fn probe(&self) -> Result<ServerInfo> {
        let budget = OperationBudget::new(self.limits())?;
        return self.probe_budget(&budget);
    }

    pub(crate) fn probe_budget(&self, budget: &OperationBudget) -> Result<ServerInfo> {
        if let Some(info) = &self.inner.cached_info {
            if self
                .inner
                .bound
                .as_ref()
                .is_some_and(|identity| return identity != &info.identity)
            {
                return Err(Error::ServerChanged);
            }
            if let Some(dispatcher) = &self.inner.lifetime {
                dispatcher.ensure_live()?;
            }
            return Ok(info.clone());
        }

        let fmt = record_format(&IDENTITY_FIELDS);
        let cmd = Command::with_args("display-message", &["-p", &fmt])?;

        let res = self.run_with_budget(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
            budget,
        )?;
        res.check_success(cmd.name())?;

        let mut input = res.stdout.as_slice();
        let row = read_record_bytes_fields(&mut input, res.stdout.len())?;

        if !input.is_empty() {
            return Err(Error::Protocol("unexpected extra probe data".to_string()));
        }
        let identity = self.verified_identity(&row)?;

        return Ok(ServerInfo {
            version: parse_version(&identity.version),
            identity,
            raw: row,
        });
    }

    /// Decodes identity fields produced by [`IDENTITY_FIELDS`] and checks them against
    /// this handle's bound identity.
    pub(crate) fn verified_identity(&self, row: &[Vec<u8>]) -> Result<ServerIdentity> {
        let [pid, start_time, socket_path, version, evidence] = row else {
            return Err(Error::Protocol("malformed identity record".to_string()));
        };
        let pid = String::from_utf8(pid.clone()).map_err(Error::RecordEncoding)?;
        let start_time = String::from_utf8(start_time.clone()).map_err(Error::RecordEncoding)?;
        let version = String::from_utf8(version.clone()).map_err(Error::RecordEncoding)?;
        let parsed = parse_version(&version);
        let openbsd =
            parsed.major == 0 && parsed.minor == 0 && parsed.suffix.starts_with("openbsd-");

        if !parsed.at_least(3, 7) && !(openbsd && !evidence.is_empty()) {
            return Err(Error::Unsupported(
                "tmux version (requires 3.7+)".to_string(),
            ));
        }
        let identity = ServerIdentity {
            pid: parse_field(Some(&pid), "pid")?,
            start_time: parse_field(Some(&start_time), "start_time")?,
            socket_path: PathBuf::from(OsString::from_vec(socket_path.clone())),
            version,
        };
        if self
            .inner
            .bound
            .as_ref()
            .is_some_and(|bound| return bound != &identity)
        {
            return Err(Error::ServerChanged);
        }
        return Ok(identity);
    }

    /// Returns the installed tmux executable version without starting or contacting a daemon.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux cannot start or exits unsuccessfully, or its version text is not valid UTF-8.
    pub fn version(&self) -> Result<Version> {
        let output = self.execute_args(&["-V".into()], None)?;
        output.check_success("-V")?;
        let s = String::from_utf8(output.stdout).map_err(|source| {
            return Error::protocol_source("version output is not utf-8", source);
        })?;
        return Ok(parse_version(s.trim()));
    }

    /// Returns the tmux command usage string without starting or contacting a daemon.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux cannot start, output exceeds its byte limit, or the usage text is not valid UTF-8.
    pub fn usage(&self) -> Result<String> {
        let output = self.execute_args(&["-h".into()], None)?;
        let s = if !output.stdout.is_empty() {
            String::from_utf8(output.stdout)
        } else {
            String::from_utf8(output.stderr)
        }
        .map_err(|source| return Error::protocol_source("usage output is not utf-8", source))?;
        return Ok(s.trim().to_string());
    }

    /// Sends `SIGUSR1` to the active tmux daemon requesting that it recreate its listening socket file.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon cannot be probed or the signal cannot be delivered.
    pub fn recreate_socket(&self) -> Result<()> {
        let info = self.probe()?;
        return send_signal(info.identity.pid, Signal::USR1);
    }

    /// Sends `SIGUSR2` to the active tmux daemon toggling debug logging on or off.
    ///
    /// # Errors
    ///
    /// Returns an error if the daemon cannot be probed or the signal cannot be delivered.
    pub fn toggle_logging(&self) -> Result<()> {
        let info = self.probe()?;
        return send_signal(info.identity.pid, Signal::USR2);
    }

    pub(crate) fn prepare_std_command(&self, args: &[OsString]) -> StdCommand {
        return self.inner.runner.prepare(args);
    }

    pub(crate) fn execute_args(
        &self,
        args: &[OsString],
        input: Option<&[u8]>,
    ) -> Result<CommandResult> {
        self.ensure_subprocess()?;
        return self.inner.runner.execute(args, input);
    }
}

fn send_signal(pid: u32, sig: Signal) -> Result<()> {
    if pid == 0 {
        return Err(Error::NoServer);
    }
    let Ok(raw_pid) = i32::try_from(pid) else {
        return Err(Error::InvalidArgument(format!("invalid pid: {pid}")));
    };
    let Some(proc_pid) = Pid::from_raw(raw_pid) else {
        return Err(Error::InvalidArgument(format!("invalid pid: {pid}")));
    };
    return kill_process(proc_pid, sig).map_err(|e| return Error::Io(e.into()));
}

fn absolute_path(path: &Path, cwd: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    return cwd.join(path);
}

fn resolve_cwd(config: &Config) -> Result<PathBuf> {
    let cwd = env::current_dir().map_err(Error::Io)?;
    let dir = config
        .dir
        .as_deref()
        .map_or_else(|| return cwd.clone(), |dir| return absolute_path(dir, &cwd));
    if !dir.is_dir() {
        return Err(Error::InvalidArgument(format!(
            "dir is not a directory: {dir:?}"
        )));
    }
    return Ok(dir);
}

fn resolve_binary(
    binary: &Path,
    env_map: &HashMap<OsString, OsString>,
    cwd: &Path,
) -> Result<PathBuf> {
    let binary = if binary.as_os_str().is_empty() {
        Path::new("tmux")
    } else {
        binary
    };
    let mut denied = false;
    let mut check = |candidate: PathBuf| -> Result<Option<PathBuf>> {
        match fs::metadata(&candidate) {
            Ok(metadata) if metadata.is_file() && metadata.permissions().mode() & 0o111 != 0 => {
                match accessat(CWD, &candidate, Access::EXEC_OK, AtFlags::EACCESS) {
                    Ok(()) => return Ok(Some(candidate)),
                    Err(error) if error == Errno::ACCESS || error == Errno::PERM => {
                        denied = true;
                        return Ok(None);
                    }
                    Err(error) if error == Errno::NOENT || error == Errno::NOTDIR => {
                        return Ok(None);
                    }
                    Err(error) => return Err(Error::Io(IoError::from(error))),
                }
            }
            Ok(_) => {
                denied = true;
                return Ok(None);
            }
            Err(error)
                if error.kind() == ErrorKind::NotFound
                    || error.kind() == ErrorKind::NotADirectory =>
            {
                return Ok(None);
            }
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                denied = true;
                return Ok(None);
            }
            Err(error) => return Err(Error::Io(error)),
        }
    };
    if binary.as_os_str().as_bytes().contains(&b'/') {
        if let Some(path) = check(absolute_path(binary, cwd))? {
            return Ok(path);
        }
    } else if let Some(path) = env_map.get(OsStr::new("PATH")) {
        for dir in env::split_paths(path) {
            if let Some(path) = check(absolute_path(&dir, cwd).join(binary))? {
                return Ok(path);
            }
        }
    }

    let kind = if denied {
        ErrorKind::PermissionDenied
    } else {
        ErrorKind::NotFound
    };

    return Err(Error::Io(IoError::new(
        kind,
        format!("executable not found or not executable: {binary:?}"),
    )));
}

/// Resolves the selected endpoint without contacting tmux or requiring its socket to exist.
///
/// # Errors
///
/// Returns an error for invalid configuration, working directory, or nonempty malformed `TMUX`.
pub fn resolve_endpoint(config: &Config) -> Result<Endpoint> {
    config.validate()?;

    let mut frozen = config.clone();
    let env_map = frozen
        .env
        .take()
        .unwrap_or_else(|| return env::vars_os().collect());
    frozen.env = Some(env_map.clone());
    frozen.validate()?;
    let cwd = resolve_cwd(&frozen)?;
    return resolve_endpoint_with(&frozen, &env_map, &cwd);
}

fn resolve_endpoint_with(
    config: &Config,
    env_map: &HashMap<OsString, OsString>,
    cwd: &Path,
) -> Result<Endpoint> {
    let temp_dir = env_map
        .get(OsStr::new("TMUX_TMPDIR"))
        .filter(|value| return !value.is_empty())
        .map_or_else(
            || return PathBuf::from("/tmp"),
            |value| return absolute_path(Path::new(value), cwd),
        );
    let socket = match &config.socket {
        Some(socket) => socket.clone(),
        None => match env_map
            .get(OsStr::new("TMUX"))
            .filter(|value| return !value.is_empty())
        {
            Some(value) => Socket::Path(parse_environment(value, None)?.socket_path),
            None => Socket::Name("default".to_string()),
        },
    };
    return Ok(Endpoint {
        socket: Some(socket),
        temp_dir,
        uid: getuid().as_raw(),
    });
}
