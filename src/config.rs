//! Configuration and endpoint settings for tmux execution.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::wire::valid_string;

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
pub enum UTF8Mode {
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
    /// Maximum duration for a single command before cancellation.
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

/// Records the exact socket selection parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Explicit path to the UNIX domain socket (`-S` flag).
    pub socket_path: Option<PathBuf>,
    /// Short socket name (`-L` flag), e.g. "default".
    pub socket_name: Option<String>,
    /// Base directory containing named sockets (`TMUX_TMPDIR` or `/tmp`).
    pub temp_dir: PathBuf,
    /// User ID owning the tmux socket directory (`tmux-<uid>`).
    pub uid: u32,
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = &self.socket_path {
            return write!(f, "{}", path.display());
        } else if let Some(name) = &self.socket_name {
            return write!(f, "{}/tmux-{}/{}", self.temp_dir.display(), self.uid, name);
        } else {
            return write!(f, "{}/tmux-{}/default", self.temp_dir.display(), self.uid);
        }
    }
}

/// Specifies how to locate a tmux daemon and configure subprocess execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Executable path or name. If empty, defaults to "tmux" found in `PATH`.
    pub binary: PathBuf,
    /// Absolute path to the server socket (`-S` flag).
    pub socket_path: Option<PathBuf>,
    /// Named socket (`-L` flag) under `TMUX_TMPDIR`.
    pub socket_name: Option<String>,
    /// Alternate configuration file (`-f` flag).
    pub config_file: Option<PathBuf>,
    /// Process environment for tmux subprocesses.
    pub env: Option<Vec<String>>,
    /// Working directory for subprocess execution.
    pub dir: Option<PathBuf>,
    /// Resource limits.
    pub limits: Limits,
    /// UTF-8 flag emission mode.
    pub utf8: UTF8Mode,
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
            socket_path: None,
            socket_name: None,
            config_file: None,
            env: None,
            dir: None,
            limits: Limits::default(),
            utf8: UTF8Mode::default(),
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

    /// Sets the socket name (`-L` flag).
    #[must_use]
    pub fn with_socket_name(mut self, name: impl Into<String>) -> Self {
        self.socket_name = Some(name.into());
        self.socket_path = None;
        return self;
    }

    /// Sets the socket path (`-S` flag).
    #[must_use]
    pub fn with_socket_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.socket_path = Some(path.into());
        self.socket_name = None;
        return self;
    }

    /// Sets the alternate config file path (`-f` flag).
    #[must_use]
    pub fn with_config_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.config_file = Some(file.into());
        return self;
    }

    /// Sets the working directory for subprocesses.
    #[must_use]
    pub fn with_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        return self;
    }

    /// Sets the operational resource limits.
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        return self;
    }

    /// Sets whether 256-color support is forced (`-2` flag).
    #[must_use]
    pub const fn with_colors_256(mut self, enabled: bool) -> Self {
        self.colors_256 = enabled;
        return self;
    }

    /// Sets the UTF-8 mode.
    #[must_use]
    pub const fn with_utf8(mut self, mode: UTF8Mode) -> Self {
        self.utf8 = mode;
        return self;
    }

    /// Sets the log verbosity level.
    #[must_use]
    pub const fn with_log_level(mut self, level: LogLevel) -> Self {
        self.log_level = level;
        return self;
    }

    /// Sets terminal features overrides (`-T` flag).
    #[must_use]
    pub fn with_terminal_features(mut self, features: Vec<String>) -> Self {
        self.terminal_features = features;
        return self;
    }

    /// Validates the configuration values.
    pub fn validate(&self) -> Result<()> {
        if self.socket_path.is_some() && self.socket_name.is_some() {
            return Err(Error::InvalidArgument(
                "cannot specify both socket_path and socket_name".to_string(),
            ));
        }

        if let Some(name) = &self.socket_name {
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

        if let Some(path) = &self.socket_path {
            if !valid_string(&path.to_string_lossy()) {
                return Err(Error::InvalidArgument(
                    "socket path contains NUL byte".to_string(),
                ));
            }
        }

        if let Some(file) = &self.config_file {
            if !valid_string(&file.to_string_lossy()) {
                return Err(Error::InvalidArgument(
                    "config file contains NUL byte".to_string(),
                ));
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

        return Ok(());
    }
}
