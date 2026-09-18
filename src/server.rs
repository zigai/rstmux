//! Primary tmux server endpoint handle and execution dispatcher.

use std::collections::HashMap;
use std::env;
use std::fmt;
use std::fs::canonicalize;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::sync::Arc;

use rustix::process::{Pid, Signal, getuid, kill_process};

use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::{Config, Endpoint, Limits, LogLevel, StartPolicy, UTF8Mode};
use crate::error::{Error, Result};
use crate::executor::Runner;
use crate::wire::{parse_records, record_format};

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
    pub socket_path: String,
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
    runner: Runner,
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
        return write!(f, "tmux.Server({})", self.inner.endpoint);
    }
}

impl Server {
    /// Validates and freezes configuration into an immutable [`Server`] handle.
    ///
    /// This method does NOT spawn a process or contact a daemon.
    pub fn new(config: Config) -> Result<Self> {
        config.validate()?;

        let mut env_map = None;
        if let Some(env_list) = &config.env {
            let mut map = HashMap::new();
            for item in env_list {
                if let Some((k, v)) = item.split_once('=') {
                    map.insert(k.to_string(), v.to_string());
                }
            }
            env_map = Some(map);
        }

        let dir = match &config.dir {
            Some(d) => {
                let abs = canonicalize(d).map_err(Error::Io)?;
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

        let runner = Runner::new(binary, env_map, dir, config.limits);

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
                runner: Runner::new(
                    self.inner.runner.binary().to_path_buf(),
                    None,
                    self.inner.config.dir.clone(),
                    self.inner.config.limits,
                ),
                bound: Some(identity),
            }),
        };
    }

    /// Returns the base command-line flags prepended to all tmux invocations.
    #[must_use]
    pub fn base_args(&self, allow_start: bool) -> Vec<String> {
        let mut args = Vec::new();

        if self.inner.config.utf8 != UTF8Mode::Omit {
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

        if !allow_start || self.inner.bound.is_some() {
            args.push("-N".to_string());
        }

        if let Some(path) = &self.inner.endpoint.socket_path {
            args.push("-S".to_string());
            args.push(path.to_string_lossy().to_string());
        } else if let Some(name) = &self.inner.endpoint.socket_name {
            args.push("-L".to_string());
            args.push(name.clone());
        }

        if let Some(file) = &self.inner.config.config_file {
            args.push("-f".to_string());
            args.push(file.to_string_lossy().to_string());
        }

        return args;
    }

    /// Executes a single raw tmux command with default run options.
    pub fn run(&self, cmd: Command) -> Result<CommandResult> {
        return self.run_with(cmd, RunOptions::default());
    }

    /// Executes a single raw tmux command with explicit run options.
    pub fn run_with(&self, cmd: Command, opts: RunOptions) -> Result<CommandResult> {
        let allow_start = opts.start == StartPolicy::AllowStart;
        let mut full_args = self.base_args(allow_start);
        full_args.extend(cmd.wire_args());

        return self.inner.runner.execute(&full_args, opts.input.as_deref());
    }

    /// Executes a sequence of raw tmux commands with default run options.
    pub fn run_sequence(&self, seq: CommandSequence) -> Result<CommandResult> {
        return self.run_sequence_with(seq, RunOptions::default());
    }

    /// Executes a sequence of raw tmux commands with explicit run options.
    pub fn run_sequence_with(
        &self,
        seq: CommandSequence,
        opts: RunOptions,
    ) -> Result<CommandResult> {
        let allow_start = opts.start == StartPolicy::AllowStart;
        let mut full_args = self.base_args(allow_start);
        full_args.extend(seq.to_wire_args());

        return self.inner.runner.execute(&full_args, opts.input.as_deref());
    }

    /// Verifies communication with the daemon and returns its runtime identity.
    ///
    /// Requires an active running daemon and fails with [`Error::NoServer`] if none is listening.
    pub fn probe(&self) -> Result<ServerInfo> {
        let fields = ["pid", "start_time", "socket_path", "version"];
        let fmt = record_format(&fields);
        let cmd = Command::new("display-message", &["-p", &fmt])?;

        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::NoServer);
        }

        let rows = parse_records(&res.stdout, fields.len())?;
        let row = rows
            .first()
            .ok_or_else(|| return Error::Protocol("empty probe response".to_string()))?;

        let pid_str = row
            .first()
            .ok_or_else(|| return Error::Protocol("missing pid".to_string()))?;
        let start_time_str = row
            .get(1)
            .ok_or_else(|| return Error::Protocol("missing start_time".to_string()))?;
        let socket_path = row
            .get(2)
            .ok_or_else(|| return Error::Protocol("missing socket_path".to_string()))?
            .clone();
        let version = row
            .get(3)
            .ok_or_else(|| return Error::Protocol("missing version".to_string()))?
            .clone();

        let pid = pid_str
            .parse::<u32>()
            .map_err(|_| return Error::Protocol(format!("invalid pid: {pid_str}")))?;
        let start_time = start_time_str
            .parse::<i64>()
            .map_err(|_| return Error::Protocol(format!("invalid start_time: {start_time_str}")))?;

        let identity = ServerIdentity {
            pid,
            start_time,
            socket_path,
            version: version.clone(),
        };

        if let Some(bound) = &self.inner.bound {
            if bound != &identity {
                return Err(Error::ServerChanged);
            }
        }

        return Ok(ServerInfo {
            identity,
            version,
            raw: row.clone(),
        });
    }

    /// Returns the installed tmux executable version without starting or contacting a daemon.
    pub fn version(&self) -> Result<String> {
        let mut cmd = StdCommand::new(self.inner.runner.binary());
        cmd.arg("-V");
        let output = cmd.output().map_err(Error::Io)?;
        let s = String::from_utf8(output.stdout)
            .map_err(|_| return Error::Protocol("version output is not utf-8".to_string()))?;
        return Ok(s.trim().to_string());
    }

    /// Returns the tmux command usage string without starting or contacting a daemon.
    pub fn usage(&self) -> Result<String> {
        let mut cmd = StdCommand::new(self.inner.runner.binary());
        cmd.arg("-h");
        let output = cmd.output().map_err(Error::Io)?;
        let s = if !output.stdout.is_empty() {
            String::from_utf8(output.stdout)
        } else {
            String::from_utf8(output.stderr)
        }
        .map_err(|_| return Error::Protocol("usage output is not utf-8".to_string()))?;
        return Ok(s.trim().to_string());
    }

    /// Sends `SIGUSR1` to the active tmux daemon requesting that it recreate its listening socket file.
    pub fn recreate_socket(&self) -> Result<()> {
        let info = self.probe()?;
        return send_signal(info.identity.pid, Signal::USR1);
    }

    /// Sends `SIGUSR2` to the active tmux daemon toggling debug logging on or off.
    pub fn toggle_logging(&self) -> Result<()> {
        let info = self.probe()?;
        return send_signal(info.identity.pid, Signal::USR2);
    }

    pub(crate) fn prepare_std_command(&self, args: &[String]) -> StdCommand {
        let mut cmd = StdCommand::new(self.inner.runner.binary());
        cmd.args(args);
        if let Some(dir) = &self.inner.config.dir {
            cmd.current_dir(dir);
        }
        if let Some(env_list) = &self.inner.config.env {
            cmd.env_clear();
            for item in env_list {
                if let Some((k, v)) = item.split_once('=') {
                    cmd.env(k, v);
                }
            }
        }
        return cmd;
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
    let name = binary.to_string_lossy();
    if name.contains('/') {
        if binary.is_file() {
            return Ok(binary.to_path_buf());
        }
        return Err(Error::InvalidArgument(format!(
            "binary not found: {}",
            binary.display()
        )));
    }

    if let Ok(path_var) = env::var("PATH") {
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

    if let Some(path) = &config.socket_path {
        return Endpoint {
            socket_path: Some(path.clone()),
            socket_name: None,
            temp_dir,
            uid,
        };
    }

    if let Some(name) = &config.socket_name {
        return Endpoint {
            socket_path: None,
            socket_name: Some(name.clone()),
            temp_dir,
            uid,
        };
    }

    let ambient_tmux = env_map
        .and_then(|m| return m.get("TMUX"))
        .cloned()
        .or_else(|| return env::var("TMUX").ok());

    if let Some(tmux_var) = ambient_tmux {
        if let Some((socket_path, _)) = tmux_var.split_once(',') {
            return Endpoint {
                socket_path: Some(PathBuf::from(socket_path)),
                socket_name: None,
                temp_dir,
                uid,
            };
        }
    }

    return Endpoint {
        socket_path: None,
        socket_name: Some("default".to_string()),
        temp_dir,
        uid,
    };
}
