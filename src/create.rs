//! Session, window, and pane creation options and process launchers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::command::CommandArg;
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::wire::{literal_format_os, valid_string};

/// Split orientation for panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Direction {
    /// Horizontal split, creating a pane to the left or right (`-h` flag).
    #[default]
    Horizontal,
    /// Vertical split, creating a pane above or below (`-v` flag).
    Vertical,
}

/// Explicit size specification for pane splits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitSize {
    /// Exact cell count (columns or rows).
    Cells(usize),
    /// Percentage of the available window dimension (1..=100).
    Percent(u8),
}

/// Dimensions in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    /// Width in columns.
    pub width: usize,
    /// Height in rows.
    pub height: usize,
}

impl Size {
    /// Constructs a [`Size`] with the given width and height dimensions.
    #[must_use]
    pub const fn new(width: usize, height: usize) -> Self {
        return Self { width, height };
    }
}

// tmux treats a single program operand as shell text; this fixed launcher forces an
// execvp of a zero-argument executable instead.
const EXEC_LAUNCHER: &str = r#"exec "$@""#;

/// Specifies how an initial process is launched in a session, window, or pane.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Program {
    /// Runs tmux's configured default-shell.
    #[default]
    Default,
    /// Executes a binary with literal command-line arguments without shell expansion.
    Exec {
        /// Executable command name or path.
        command: String,
        /// Command-line arguments.
        args: Vec<String>,
    },
    /// Passes script directly to the user's shell via `$SHELL -c`.
    Shell(String),
}

impl Program {
    /// Creates a program that executes a binary with no arguments.
    #[must_use]
    pub fn exec(command: impl Into<String>) -> Self {
        return Self::Exec {
            command: command.into(),
            args: Vec::new(),
        };
    }

    /// Creates a program that executes a binary with arguments.
    #[must_use]
    pub fn exec_with_args(command: impl Into<String>, args: &[impl AsRef<str>]) -> Self {
        return Self::Exec {
            command: command.into(),
            args: args.iter().map(|a| return a.as_ref().to_string()).collect(),
        };
    }

    /// Adds a single argument to this program execution.
    ///
    /// Returns [`Error::InvalidArgument`] for [`Program::Shell`] or [`Program::Default`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for a shell or default program, or an argument containing NUL.
    pub fn arg(mut self, arg: impl AsRef<str>) -> Result<Self> {
        let Self::Exec { args, .. } = &mut self else {
            return Err(Error::InvalidArgument(
                "arguments can only be added to an executable program".to_string(),
            ));
        };
        args.push(arg.as_ref().to_string());
        return Ok(self);
    }

    /// Adds multiple arguments to this program execution.
    ///
    /// Returns [`Error::InvalidArgument`] for [`Program::Shell`] or [`Program::Default`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] for a shell or default program, or an argument containing NUL.
    pub fn args(mut self, new_args: &[impl AsRef<str>]) -> Result<Self> {
        let Self::Exec { args, .. } = &mut self else {
            return Err(Error::InvalidArgument(
                "arguments can only be added to an executable program".to_string(),
            ));
        };
        for a in new_args {
            args.push(a.as_ref().to_string());
        }

        return Ok(self);
    }

    /// Creates a program that passes a script to the shell.
    #[must_use]
    pub fn shell(script: impl Into<String>) -> Self {
        return Self::Shell(script.into());
    }

    /// Returns the argv tokens representing this program execution.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if an executable name, argument, or shell command contains NUL.
    pub fn argv(&self) -> Result<Vec<String>> {
        match self {
            Self::Default => return Ok(Vec::new()),
            Self::Exec { command, args } => {
                if !valid_string(command) {
                    return Err(Error::InvalidArgument(
                        "executable contains NUL".to_string(),
                    ));
                }
                if command.is_empty() {
                    return Err(Error::InvalidArgument("empty executable name".to_string()));
                }

                for a in args {
                    if !valid_string(a) {
                        return Err(Error::InvalidArgument(
                            "program argument contains NUL".to_string(),
                        ));
                    }
                }

                if !args.is_empty() {
                    let mut out = Vec::with_capacity(args.len().saturating_add(1));
                    out.push(command.clone());
                    out.extend(args.clone());
                    return Ok(out);
                }

                if command.starts_with('-') && !command.contains('/') {
                    return Err(Error::Unsupported(
                        "zero-argument executable beginning with dash; use an explicit path"
                            .to_string(),
                    ));
                }
                return Ok(vec![
                    "/bin/sh".to_string(),
                    "-c".to_string(),
                    EXEC_LAUNCHER.to_string(),
                    "rstmux-exec".to_string(),
                    command.clone(),
                ]);
            }
            Self::Shell(script) => {
                if !valid_string(script) {
                    return Err(Error::InvalidArgument("script contains NUL".to_string()));
                }
                return Ok(vec![script.clone()]);
            }
        }
    }
}

/// Options for creating a new session via [`crate::Server::new_session`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewSessionOptions {
    /// Session name (cannot contain colons or periods).
    pub name: Option<String>,
    /// Working directory for the session's first window.
    pub dir: Option<PathBuf>,
    /// Initial window name.
    pub window: Option<String>,
    /// Initial program.
    pub program: Option<Program>,
    /// Environment variables for the program wrapper.
    pub env: Option<HashMap<String, String>>,
    /// Native session environment variables (`-e KEY=VAL`).
    pub session_env: Option<HashMap<String, String>>,
    /// Window size in character cells.
    pub size: Option<Size>,
    /// Daemon auto-spawn start policy.
    pub start: StartPolicy,
    /// Session group to join, by exact group name or exact name of a member session.
    pub group: Option<String>,
}

impl NewSessionOptions {
    /// Sets the session name.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        return self;
    }

    /// Sets the initial working directory.
    #[must_use]
    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        return self;
    }

    /// Sets the initial window name.
    #[must_use]
    pub fn window(mut self, name: impl Into<String>) -> Self {
        self.window = Some(name.into());
        return self;
    }

    /// Sets the program to execute in the initial window.
    #[must_use]
    pub fn program(mut self, prog: Program) -> Self {
        self.program = Some(prog);
        return self;
    }

    /// Sets the initial window dimensions.
    #[must_use]
    pub const fn size(mut self, size: Size) -> Self {
        self.size = Some(size);
        return self;
    }
}

/// Placement for a new window relative to the target window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Placement {
    /// Insert new window before the target window (`-b` flag).
    Before,
    /// Insert new window after the target window (`-a` flag).
    After,
}

/// Options for creating a new window via [`crate::handles::Session::new_window`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewWindowOptions {
    /// Window name (`#{window_name}`).
    pub name: Option<String>,
    /// Working directory for the initial pane.
    pub dir: Option<PathBuf>,
    /// Initial command.
    pub program: Option<Program>,
    /// Environment variable overrides via execution wrapper.
    pub env: Option<HashMap<String, String>>,
    /// Native tmux environment variables (`-e KEY=VAL`).
    pub tmux_env: Option<HashMap<String, String>>,
    /// Explicit window slot index in the session.
    pub index: Option<usize>,
    /// Placement relative to the target window (`-b` or `-a` flag).
    pub placement: Option<Placement>,
    /// Select the new window immediately upon creation.
    pub select: bool,
}

impl NewWindowOptions {
    /// Sets the window name.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        return self;
    }

    /// Sets the working directory.
    #[must_use]
    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        return self;
    }

    /// Sets the program to execute.
    #[must_use]
    pub fn program(mut self, prog: Program) -> Self {
        self.program = Some(prog);
        return self;
    }

    /// Sets the placement relative to the target window.
    #[must_use]
    pub const fn placement(mut self, placement: Placement) -> Self {
        self.placement = Some(placement);
        return self;
    }

    /// Insert new window before the target window (`-b` flag).
    #[must_use]
    pub const fn before(mut self) -> Self {
        self.placement = Some(Placement::Before);
        return self;
    }

    /// Insert new window after the target window (`-a` flag).
    #[must_use]
    pub const fn after(mut self) -> Self {
        self.placement = Some(Placement::After);
        return self;
    }
}

/// Options for splitting a pane via [`crate::handles::Pane::split`].
#[expect(
    clippy::struct_excessive_bools,
    reason = "tmux split flags are independent options"
)]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SplitOptions {
    /// Direction: Horizontal or Vertical.
    pub direction: Direction,
    /// Pane size (cells or percentage).
    pub size: Option<SplitSize>,
    /// Working directory for the new pane.
    pub dir: Option<PathBuf>,
    /// Initial program.
    pub program: Option<Program>,
    /// Environment variable overrides via execution wrapper.
    pub env: Option<HashMap<String, String>>,
    /// Native tmux environment variables (`-e KEY=VAL`).
    pub tmux_env: Option<HashMap<String, String>>,
    /// Whether the new pane gains focus immediately.
    pub select: bool,
    /// Place the new pane before (above/left of) the target pane (`-b` flag).
    pub before: bool,
    /// Full-window span split (`-f` flag).
    pub full_span: bool,
    /// Remove the original pane only after the split succeeds.
    pub kill_target: bool,
    /// Zoom the new pane (`-Z`).
    pub zoom: bool,
    /// Literal pane title (`-T`, tmux 3.8+).
    pub title: Option<String>,
    /// Literal exit message (`-m`, tmux 3.7+).
    pub message: Option<String>,
    /// Border line character set (`-B`, tmux 3.8+).
    pub border_lines: Option<String>,
    /// Pane style (`-s`, tmux 3.7+).
    pub style: Option<String>,
    /// Active border style (`-S`, tmux 3.7+).
    pub active_border_style: Option<String>,
    /// Inactive border style (`-R`, tmux 3.7+).
    pub inactive_border_style: Option<String>,
}

impl SplitOptions {
    pub(crate) fn validate(&self) -> Result<()> {
        if matches!(
            self.size,
            Some(SplitSize::Cells(0) | SplitSize::Percent(0 | 101..))
        ) {
            return Err(Error::InvalidArgument("invalid split size".to_string()));
        }
        for value in [
            &self.title,
            &self.message,
            &self.style,
            &self.active_border_style,
            &self.inactive_border_style,
        ]
        .into_iter()
        .flatten()
        {
            if !valid_string(value) {
                return Err(Error::InvalidArgument(
                    "split text contains NUL".to_string(),
                ));
            }
        }

        if let Some(lines) = self.border_lines.as_deref()
            && !matches!(
                lines,
                "double" | "heavy" | "number" | "simple" | "single" | "spaces"
            )
        {
            return Err(Error::InvalidArgument(
                "invalid split border lines".to_string(),
            ));
        }
        return Ok(());
    }

    /// Sets the split direction.
    #[must_use]
    pub const fn direction(mut self, dir: Direction) -> Self {
        self.direction = dir;
        return self;
    }

    /// Sets the pane size.
    #[must_use]
    pub const fn size(mut self, size: SplitSize) -> Self {
        self.size = Some(size);
        return self;
    }

    /// Sets the working directory.
    #[must_use]
    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        return self;
    }

    /// Sets the program to run in the new pane.
    #[must_use]
    pub fn program(mut self, prog: Program) -> Self {
        self.program = Some(prog);
        return self;
    }
}

/// Options for respawning a window or pane.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RespawnOptions {
    /// Terminate any active process in the target before respawning (`-k` flag).
    pub kill: bool,
    /// Working directory for the respawned process.
    pub dir: Option<PathBuf>,
    /// Process to launch.
    pub program: Option<Program>,
    /// Environment variables for execution wrapper.
    pub env: Option<HashMap<String, String>>,
    /// Native tmux environment variables (`-e KEY=VAL`).
    pub tmux_env: Option<HashMap<String, String>>,
}

impl RespawnOptions {
    /// Sets whether to terminate active process before respawning.
    #[must_use]
    pub const fn kill(mut self, kill: bool) -> Self {
        self.kill = kill;
        return self;
    }

    /// Sets the working directory.
    #[must_use]
    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        return self;
    }

    /// Sets the program to launch.
    #[must_use]
    pub fn program(mut self, prog: Program) -> Self {
        self.program = Some(prog);
        return self;
    }
}

// Exports assignments up to the `--` marker, then execs the program. Assignments always
// contain `=`, so none can be mistaken for the marker, and no launcher variable can be
// overwritten by a caller-chosen name.
const ENVIRONMENT_LAUNCHER: &str =
    r#"while [ "$1" != "--" ]; do export "$1" || exit; shift; done; shift; exec "$@""#;

// Runs the script with the caller's shell after `env` applies the assignments.
const SHELL_ENVIRONMENT_LAUNCHER: &str =
    r#"s=$1; shift; exec env "$@" "${SHELL:-/bin/sh}" -c "$s""#;

fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    return bytes
        .next()
        .is_some_and(|first| return first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| return byte.is_ascii_alphanumeric() || byte == b'_');
}

fn wrap_program_env(
    program: &Program,
    program_argv: Vec<String>,
    env: &HashMap<String, String>,
) -> Result<Vec<String>> {
    let mut assignments = Vec::with_capacity(env.len());
    let mut sorted: Vec<_> = env.iter().collect();
    sorted.sort_by_key(|(k, _)| return *k);
    for (k, v) in sorted {
        if !valid_env_name(k) || !valid_string(v) {
            return Err(Error::InvalidArgument(format!(
                "invalid environment variable: {k:?}"
            )));
        }
        assignments.push(format!("{k}={v}"));
    }

    match program {
        Program::Default => {
            return Err(Error::Unsupported(
                "Env requires explicit Exec or Shell Program".to_string(),
            ));
        }
        Program::Exec { command, .. } => {
            if command.starts_with('-') && !command.contains('/') {
                return Err(Error::Unsupported(
                    "environment launcher requires an explicit path for a leading-dash executable"
                        .to_string(),
                ));
            }
            // Program::argv adds its own launcher for zero-argument executables; the
            // environment launcher already execs without shell interpretation.
            let tail = match program_argv.as_slice() {
                [sh, flag, launcher, _, command]
                    if sh == "/bin/sh" && flag == "-c" && launcher == EXEC_LAUNCHER =>
                {
                    vec![command.clone()]
                }
                _ => program_argv,
            };
            let mut argv = vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                ENVIRONMENT_LAUNCHER.to_string(),
                "rstmux-env".to_string(),
            ];
            argv.extend(assignments);
            argv.push("--".to_string());
            argv.extend(tail);
            return Ok(argv);
        }
        Program::Shell(script) => {
            let mut argv = vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                SHELL_ENVIRONMENT_LAUNCHER.to_string(),
                "rstmux-env".to_string(),
                script.clone(),
            ];
            argv.extend(assignments);
            return Ok(argv);
        }
    }
}

/// Formats program arguments, directory, and environment into tmux command tokens.
///
/// # Errors
///
/// Returns an error for invalid working directory or environment names and values, or invalid program arguments.
pub fn build_program_args(
    dir: Option<&Path>,
    env: Option<&HashMap<String, String>>,
    tmux_env: Option<&HashMap<String, String>>,
    program: Option<&Program>,
) -> Result<Vec<CommandArg>> {
    let dir = dir
        .map(|dir| return literal_format_os(dir.as_os_str()))
        .transpose()?;
    let mut args = Vec::new();

    if let Some(tenv) = tmux_env {
        let mut sorted: Vec<_> = tenv.iter().collect();
        sorted.sort_by_key(|(k, _)| return *k);
        for (k, v) in sorted {
            if !valid_env_name(k) || !valid_string(v) {
                return Err(Error::InvalidArgument(
                    "invalid environment variable or value".to_string(),
                ));
            }
            args.push("-e".to_string());
            args.push(format!("{k}={v}"));
        }
    }

    if let Some(prog) = program {
        let prog_argv = prog.argv()?;
        if let Some(penv) = env.filter(|penv| return !penv.is_empty()) {
            args.extend(wrap_program_env(prog, prog_argv, penv)?);
        } else {
            if !prog_argv.is_empty() {
                args.push("--".to_string());
            }
            args.extend(prog_argv);
        }
    } else if env.is_some_and(|penv| return !penv.is_empty()) {
        return Err(Error::Unsupported(
            "Env requires explicit Exec or Shell Program".to_string(),
        ));
    }

    let mut result = Vec::with_capacity(args.len() + usize::from(dir.is_some()) * 2);

    if let Some(dir) = dir {
        result.push(CommandArg::Text("-c".to_string()));
        result.push(CommandArg::Os(dir));
    }
    result.extend(args.into_iter().map(CommandArg::Text));
    return Ok(result);
}
