//! Primary tmux server endpoint handle and execution dispatcher.

use std::collections::HashMap;
use std::env;
use std::fmt;
use std::fs::canonicalize;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::Arc;
use std::time::Instant;

use rustix::process::{Pid, Signal, getuid, kill_process};

use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::{Config, Endpoint, Limits, LogLevel, Socket, StartPolicy, Utf8Mode};
use crate::error::{Error, Result};
use crate::executor::Runner;
use crate::guard;
use crate::wire::{parse_field, parse_records, record_format};

/// Format fields identifying a daemon instance, in [`Server::verified_identity`] order.
pub(crate) const IDENTITY_FIELDS: [&str; 4] = ["pid", "start_time", "socket_path", "version"];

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
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

/// Verified runtime identity and reported version of a probed tmux daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    /// Verified server identity.
    pub identity: ServerIdentity,
    /// Reported tmux version.
    pub version: String,
    /// Raw record fields returned by the probe query.
    pub raw: Vec<String>,
}

#[derive(Debug)]
struct ServerInner {
    config: Config,
    endpoint: Endpoint,
    runner: Arc<Runner>,
    bound: Option<ServerIdentity>,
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
    pub fn new(config: Config) -> Result<Self> {
        config.validate()?;

        let env_map = config.env.clone();

        let dir = match &config.dir {
            Some(d) => {
                let abs = canonicalize(d)?;
                if !abs.is_dir() {
                    return Err(Error::InvalidArgument(format!(
                        "dir is not a directory: {d:?}"
                    )));
                }
                Some(abs)
            }
            None => None,
        };

        let binary = resolve_binary(&config.binary)?;
        let endpoint = resolve_endpoint(&config, env_map.as_ref());

        let runner = Arc::new(Runner::new(binary, env_map, dir, config.limits));

        return Ok(Self {
            inner: Arc::new(ServerInner {
                config,
                endpoint,
                runner,
                bound: None,
            }),
        });
    }

    /// Returns an immutable copy of the socket endpoint parameters.
    #[must_use]
    pub fn endpoint(&self) -> &Endpoint {
        return &self.inner.endpoint;
    }

    /// Returns the active resource limits governing this server's operations.
    #[must_use]
    pub fn limits(&self) -> Limits {
        return self.inner.config.limits;
    }

    /// Reports the active execution transport.
    #[must_use]
    pub fn transport(&self) -> Transport {
        return Transport::Subprocess;
    }

    /// Reports transport restrictions without contacting tmux.
    #[must_use]
    pub fn support(&self) -> TransportSupport {
        return TransportSupport {
            raw_commands: true,
            scalar_reads: true,
            capture: true,
            binary_input: true,
            interactive_ui: true,
            terminal_attach: true,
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
            }),
        };
    }

    /// Returns the base command-line flags prepended to all tmux invocations.
    #[must_use]
    pub fn base_args(&self, policy: StartPolicy) -> Vec<String> {
        let mut args = Vec::new();

        if self.inner.config.utf8 != Utf8Mode::Omit {
            args.push("-u".to_string());
        }

        if self.inner.config.colors_256 {
            args.push("-2".to_string());
        }

        if self.inner.config.login_shell {
            args.push("-l".to_string());
        }

        match self.inner.config.log_level {
            LogLevel::Verbose => args.push("-v".to_string()),
            LogLevel::Debug => args.push("-vv".to_string()),
            LogLevel::None => {}
        }

        if !self.inner.config.terminal_features.is_empty() {
            args.push("-T".to_string());
            args.push(self.inner.config.terminal_features.join(","));
        }

        if policy == StartPolicy::ExistingOnly || self.inner.bound.is_some() {
            args.push("-N".to_string());
        }

        match &self.inner.endpoint.socket {
            Some(Socket::Path(path)) => {
                args.push("-S".to_string());
                args.push(path.to_str().unwrap_or("").to_string());
            }
            Some(Socket::Name(name)) => {
                args.push("-L".to_string());
                args.push(name.clone());
            }
            None => {}
        }

        if let Some(file) = &self.inner.config.config_file {
            args.push("-f".to_string());
            args.push(file.to_str().unwrap_or("").to_string());
        }

        return args;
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
        let mut full_args = self.base_args(opts.start);
        full_args.extend(cmd.wire_args());

        return self.inner.runner.execute(&full_args, opts.input.as_deref());
    }

    pub(crate) fn run_with_until(
        &self,
        cmd: &Command,
        opts: RunOptions,
        deadline: Instant,
    ) -> Result<CommandResult> {
        let mut full_args = self.base_args(opts.start);
        full_args.extend(cmd.wire_args());
        return self
            .inner
            .runner
            .execute_until(&full_args, opts.input.as_deref(), deadline);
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

    pub(crate) fn run_typed_until(
        &self,
        cmd: &Command,
        opts: RunOptions,
        deadline: Instant,
    ) -> Result<CommandResult> {
        return self.run_typed_with(cmd, opts, Some(deadline));
    }

    fn run_typed_with(
        &self,
        cmd: &Command,
        opts: RunOptions,
        deadline: Option<Instant>,
    ) -> Result<CommandResult> {
        let guarded = match &self.inner.bound {
            Some(bound) => Some(guard::wrap(
                &CommandSequence::new(vec![cmd.clone()]),
                bound,
                None,
                None,
            )?),
            None => None,
        };
        let command = guarded.as_ref().unwrap_or(cmd);

        let mut result = match deadline {
            Some(deadline) => self.run_with_until(command, opts, deadline)?,
            None => self.run_with(command, opts)?,
        };
        if guarded.is_some() {
            guard::unwrap(&mut result, guard::GuardScope::Server)?;
        }
        return Ok(result);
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
        let mut full_args = self.base_args(opts.start);
        full_args.extend(seq.to_wire_args());

        return self.inner.runner.execute(&full_args, opts.input.as_deref());
    }

    /// Verifies communication with the daemon and returns its runtime identity.
    ///
    /// Requires an active running daemon and fails with [`Error::NoServer`] if none is listening.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoServer`] if no daemon is listening, or an error for a failed query or malformed identity record.
    pub fn probe(&self) -> Result<ServerInfo> {
        let fmt = record_format(&IDENTITY_FIELDS);
        let cmd = Command::with_args("display-message", &["-p", &fmt])?;

        let res = self.run_with(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        res.check_success(cmd.name())?;

        let rows = parse_records(&res.stdout, IDENTITY_FIELDS.len())?;
        let row = rows
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Protocol("empty probe response".to_string()))?;
        let identity = self.verified_identity(&row)?;

        return Ok(ServerInfo {
            version: identity.version.clone(),
            identity,
            raw: row,
        });
    }

    /// Decodes identity fields produced by [`IDENTITY_FIELDS`] and checks them against
    /// this handle's bound identity.
    pub(crate) fn verified_identity(&self, row: &[String]) -> Result<ServerIdentity> {
        let [pid, start_time, socket_path, version] = row else {
            return Err(Error::Protocol("malformed identity record".to_string()));
        };
        let identity = ServerIdentity {
            pid: parse_field(Some(pid.as_str()), "pid")?,
            start_time: parse_field(Some(start_time.as_str()), "start_time")?,
            socket_path: PathBuf::from(socket_path),
            version: version.clone(),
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
    pub fn version(&self) -> Result<String> {
        let output = self.execute_args(&["-V".to_string()], None)?;
        output.check_success("-V")?;
        let s = String::from_utf8(output.stdout).map_err(|source| {
            return Error::protocol_source("version output is not utf-8", source);
        })?;
        return Ok(s.trim().to_string());
    }

    /// Returns the tmux command usage string without starting or contacting a daemon.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux cannot start, output exceeds its byte limit, or the usage text is not valid UTF-8.
    pub fn usage(&self) -> Result<String> {
        let output = self.execute_args(&["-h".to_string()], None)?;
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

    pub(crate) fn prepare_std_command(&self, args: &[String]) -> StdCommand {
        return self.inner.runner.prepare(args);
    }

    pub(crate) fn execute_args(
        &self,
        args: &[String],
        input: Option<&[u8]>,
    ) -> Result<CommandResult> {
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

fn resolve_binary(binary: &Path) -> Result<PathBuf> {
    let has_separator = binary.components().count() > 1;
    if has_separator {
        if binary.is_file() {
            return Ok(binary.to_path_buf());
        }
        return Err(Error::InvalidArgument(format!(
            "binary not found: {}",
            binary.display()
        )));
    }

    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join(binary);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    return Ok(binary.to_path_buf());
}

fn resolve_endpoint(config: &Config, env_map: Option<&HashMap<String, String>>) -> Endpoint {
    let uid = getuid().as_raw();

    let temp_dir = env_map
        .and_then(|m| return m.get("TMUX_TMPDIR"))
        .map_or_else(
            || {
                return env::var("TMUX_TMPDIR")
                    .map_or_else(|_| return PathBuf::from("/tmp"), PathBuf::from);
            },
            PathBuf::from,
        );

    if let Some(socket) = &config.socket {
        return Endpoint {
            socket: Some(socket.clone()),
            temp_dir,
            uid,
        };
    }

    let ambient_tmux = env_map
        .and_then(|m| return m.get("TMUX"))
        .cloned()
        .or_else(|| return env::var("TMUX").ok());

    if let Some(tmux_var) = ambient_tmux
        && let Some((socket_path, _)) = tmux_var.split_once(',')
    {
        return Endpoint {
            socket: Some(Socket::Path(PathBuf::from(socket_path))),
            temp_dir,
            uid,
        };
    }

    return Endpoint {
        socket: Some(Socket::Name("default".to_string())),
        temp_dir,
        uid,
    };
}
