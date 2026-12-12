//! Configuration and endpoint settings for tmux execution.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::wire::{path_contains_nul, valid_string};

/// Default command deadline (5 seconds).
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// Default output limit (4 MiB).
pub const DEFAULT_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
/// Default input limit (1 MiB).
pub const DEFAULT_INPUT_BYTES: usize = 1024 * 1024;
/// Default maximum concurrent subprocess executions.
pub const DEFAULT_CONCURRENT: usize = 8;

/// Controls whether the `-u` flag is emitted to force UTF-8 client mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Utf8Mode {
    /// Emits `-u`, forcing UTF-8 encoding for reliable wire decoding (library default).
    #[default]
    Default,
    /// Emits `-u` explicitly.
    Force,
    /// Omits `-u`, allowing tmux to auto-detect UTF-8 support from the environment.
    Omit,
}

/// Specifies tmux daemon and client file logging verbosity (`-v` / `-vv` flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LogLevel {
    /// Disables tmux file logging (default).
    #[default]
    None,
    /// Enables verbose logging (`-v` flag, creating `tmux-client/server-PID.log`).
    Verbose,
    /// Enables maximum verbosity debug logging (`-vv` flag).
    Debug,
}

/// Controls whether an operation is permitted to spawn a new tmux server daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StartPolicy {
    /// Permits tmux to start a new background server daemon if none is listening (omits `-N`).
    #[default]
    AllowStart,
    /// Requires an already running daemon; fails if no daemon is listening (emits `-N`).
    ExistingOnly,
}

/// Bounds execution time, concurrent processes, and buffers across operations on a [`crate::Server`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum duration for a single command, including queued execution and pipe I/O.
    ///
    /// Cancellation stops the client process; it cannot undo work already sent to the daemon.
    pub command_timeout: Duration,
    /// Maximum stdout/stderr bytes read from tmux before returning [`Error::OutputLimit`].
    pub output_bytes: usize,
    /// Bounds stdin and argument bytes sent to tmux before returning [`Error::InputLimit`].
    pub input_bytes: usize,
    /// Maximum number of tmux subprocesses executing simultaneously.
    pub concurrent: usize,
}

impl Default for Limits {
    fn default() -> Self {
        return Self {
            command_timeout: DEFAULT_COMMAND_TIMEOUT,
            output_bytes: DEFAULT_OUTPUT_BYTES,
            input_bytes: DEFAULT_INPUT_BYTES,
            concurrent: DEFAULT_CONCURRENT,
        };
    }
}

/// Specifies how to locate a tmux daemon socket.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Socket {
    /// Short socket name (`-L` flag), e.g. "default".
    Name(String),
    /// Explicit path to the UNIX domain socket (`-S` flag).
    Path(PathBuf),
}

impl Socket {
    /// Creates a named socket selection (`-L` flag).
    pub fn name(name: impl Into<String>) -> Self {
        return Self::Name(name.into());
    }

    /// Creates an explicit socket path selection (`-S` flag).
    pub fn path(path: impl Into<PathBuf>) -> Self {
        return Self::Path(path.into());
    }
}

impl From<PathBuf> for Socket {
    fn from(path: PathBuf) -> Self {
        return Self::Path(path);
    }
}

impl From<&Path> for Socket {
    fn from(path: &Path) -> Self {
        return Self::Path(path.to_path_buf());
    }
}

impl From<&PathBuf> for Socket {
    fn from(path: &PathBuf) -> Self {
        return Self::Path(path.clone());
    }
}

/// Records the exact socket selection parameters.
#[derive(Debug, Clone)]
pub struct Endpoint {
    /// Socket selection parameter.
    pub socket: Option<Socket>,
    /// Base directory containing named sockets (`TMUX_TMPDIR` or `/tmp`).
    pub temp_dir: PathBuf,
    /// User ID owning the tmux socket directory (`tmux-<uid>`).
    pub uid: u32,
}

impl Endpoint {
    /// Returns the selected absolute socket path without resolving filesystem links.
    #[must_use]
    pub fn socket_path(&self) -> PathBuf {
        return match &self.socket {
            Some(Socket::Path(path)) => path.clone(),
            Some(Socket::Name(name)) => self.temp_dir.join(format!("tmux-{}", self.uid)).join(name),
            None => self
                .temp_dir
                .join(format!("tmux-{}", self.uid))
                .join("default"),
        };
    }
}

impl PartialEq for Endpoint {
    fn eq(&self, other: &Self) -> bool {
        return self.socket_path() == other.socket_path();
    }
}

impl Eq for Endpoint {}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.socket {
            Some(Socket::Path(path)) => return write!(f, "{}", path.display()),
            Some(Socket::Name(name)) => {
                return write!(f, "{}/tmux-{}/{}", self.temp_dir.display(), self.uid, name);
            }
            None => {
                return write!(f, "{}/tmux-{}/default", self.temp_dir.display(), self.uid);
            }
        }
    }
}

/// Specifies how to locate a tmux daemon and configure subprocess execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Executable path or name. If empty, defaults to "tmux" found in `PATH`.
    pub binary: PathBuf,
    /// Socket selection (`-L` name or `-S` path).
    pub socket: Option<Socket>,
    /// Alternate configuration file (`-f` flag).
    pub config_file: Option<PathBuf>,
    /// Complete process environment; `None` snapshots the ambient environment at construction.
    /// An explicitly empty map does not inherit ambient variables.
    pub env: Option<HashMap<OsString, OsString>>,
    /// Working directory for subprocess execution.
    pub dir: Option<PathBuf>,
    /// Resource limits.
    pub limits: Limits,
    /// UTF-8 flag emission mode.
    pub utf8: Utf8Mode,
    /// Forces tmux to assume terminal supports 256 colors (`-2` flag).
    pub colors_256: bool,
    /// Client terminal features overrides (`-T` flag).
    pub terminal_features: Vec<String>,
    /// Logging verbosity.
    pub log_level: LogLevel,
    /// Instructs tmux to behave as a login shell (`-l` flag).
    pub login_shell: bool,
}

impl Default for Config {
    fn default() -> Self {
        return Self {
            binary: PathBuf::from("tmux"),
            socket: None,
            config_file: None,
            env: None,
            dir: None,
            limits: Limits::default(),
            utf8: Utf8Mode::default(),
            colors_256: false,
            terminal_features: Vec::new(),
            log_level: LogLevel::default(),
            login_shell: false,
        };
    }
}

impl Config {
    /// Creates a new configuration with default settings.
    #[must_use]
    pub fn new() -> Self {
        return Self::default();
    }

    /// Sets the socket selection.
    #[must_use]
    pub fn socket(mut self, socket: impl Into<Socket>) -> Self {
        self.socket = Some(socket.into());
        return self;
    }

    /// Sets the socket name (`-L` flag).
    #[must_use]
    pub fn socket_name(mut self, name: impl Into<String>) -> Self {
        self.socket = Some(Socket::Name(name.into()));
        return self;
    }

    /// Sets the socket path (`-S` flag).
    #[must_use]
    pub fn socket_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.socket = Some(Socket::Path(path.into()));
        return self;
    }

    /// Sets the alternate config file path (`-f` flag).
    #[must_use]
    pub fn config_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.config_file = Some(file.into());
        return self;
    }

    /// Sets the working directory for subprocesses.
    #[must_use]
    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        return self;
    }

    /// Sets the operational resource limits.
    #[must_use]
    pub const fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        return self;
    }

    /// Sets whether 256-color support is forced (`-2` flag).
    #[must_use]
    pub const fn colors_256(mut self, enabled: bool) -> Self {
        self.colors_256 = enabled;
        return self;
    }

    /// Sets the UTF-8 mode.
    #[must_use]
    pub const fn utf8(mut self, mode: Utf8Mode) -> Self {
        self.utf8 = mode;
        return self;
    }

    /// Sets the log verbosity level.
    #[must_use]
    pub const fn log_level(mut self, level: LogLevel) -> Self {
        self.log_level = level;
        return self;
    }

    /// Sets terminal features overrides (`-T` flag).
    #[must_use]
    pub fn terminal_features(mut self, features: Vec<String>) -> Self {
        self.terminal_features = features;
        return self;
    }

    /// Sets the executable binary path.
    #[must_use]
    pub fn binary(mut self, binary: impl Into<PathBuf>) -> Self {
        self.binary = binary.into();
        return self;
    }

    /// Sets the process environment map for tmux subprocesses.
    #[must_use]
    pub fn env(mut self, env: HashMap<OsString, OsString>) -> Self {
        self.env = Some(env);
        return self;
    }

    /// Sets whether tmux behaves as a login shell (`-l` flag).
    #[must_use]
    pub const fn login_shell(mut self, login_shell: bool) -> Self {
        self.login_shell = login_shell;
        return self;
    }

    /// Validates the configuration values.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for invalid socket names, nonabsolute socket paths, NUL-containing paths, environment entries, or invalid terminal features.
    pub fn validate(&self) -> Result<()> {
        match &self.socket {
            Some(Socket::Name(name)) => {
                if name.is_empty()
                    || name.contains('/')
                    || name.contains('\0')
                    || name == "."
                    || name == ".."
                {
                    return Err(Error::InvalidArgument(format!(
                        "invalid socket name: {name:?}"
                    )));
                }
            }
            Some(Socket::Path(path)) => {
                if path_contains_nul(path) {
                    return Err(Error::InvalidArgument(
                        "socket path contains NUL byte".to_string(),
                    ));
                }
                if !path.is_absolute() {
                    return Err(Error::InvalidArgument(
                        "socket path must be absolute".to_string(),
                    ));
                }
            }
            None => {}
        }

        if let Some(file) = &self.config_file
            && path_contains_nul(file)
        {
            return Err(Error::InvalidArgument(
                "config file contains NUL byte".to_string(),
            ));
        }

        for (label, path) in [("binary", Some(&self.binary)), ("dir", self.dir.as_ref())] {
            if path.is_some_and(|path| return path_contains_nul(path)) {
                return Err(Error::InvalidArgument(format!("{label} contains NUL byte")));
            }
        }

        if let Some(env) = &self.env {
            for (key, value) in env {
                let key = key.as_bytes();
                if key.is_empty() || key.contains(&b'=') || key.contains(&0) {
                    return Err(Error::InvalidArgument(
                        "invalid environment key".to_string(),
                    ));
                }
                if value.as_bytes().contains(&0) {
                    return Err(Error::InvalidArgument(
                        "environment value contains NUL byte".to_string(),
                    ));
                }
            }
        }

        for feat in &self.terminal_features {
            if feat.is_empty() || !valid_string(feat) || feat.contains([' ', '\t', '\r', '\n', ','])
            {
                return Err(Error::InvalidArgument(format!(
                    "invalid terminal feature: {feat:?}"
                )));
            }
        }

        if (self.limits.output_bytes as u128) > (1_u128 << 40)
            || (self.limits.input_bytes as u128) > (1_u128 << 40)
            || self.limits.concurrent > (1 << 20)
        {
            return Err(Error::InvalidArgument(
                "nonsensical resource limit".to_string(),
            ));
        }

        return Ok(());
    }
}
