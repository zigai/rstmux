//! Synchronization channels (`wait-for`), source files, format conditions, and shell scripts.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::{literal_format, literal_format_path, path_contains_nul, valid_string};

/// Options for sourcing a configuration file or text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SourceOptions {
    /// Parse-only mode without executing commands (`-n` flag).
    pub parse_only: bool,
    /// Suppresses errors if the file does not exist (`-q` flag).
    pub quiet: bool,
    /// Enables verbose logging during evaluation (`-v` flag).
    pub verbose: bool,
}

/// Options for executing a shell script or tmux commands via [`Server::run_shell`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunShellOptions {
    /// Executes asynchronously in the background without blocking (`-b` flag).
    pub background: bool,
    /// Optional execution delay (`-d` flag), sent to tmux in fractional seconds.
    pub delay: Option<Duration>,
    /// Parses and executes the script as tmux commands rather than a shell command (`-C` flag).
    pub tmux_commands: bool,
    /// Includes standard error output in the captured result (`-E` flag).
    pub include_stderr: bool,
    /// Working directory for the command (`-c` flag).
    pub dir: Option<PathBuf>,
    /// Target pane for the command (`-t` flag).
    pub target: Option<String>,
}

fn valid_channel_name(s: &str) -> bool {
    return !s.is_empty()
        && s.chars()
            .all(|c| return c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
}

impl Server {
    /// Blocks until a signal is received on the named channel via `wait-for`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid channel, a failed tmux command,
    /// or expiration of the caller's deadline.
    pub fn wait_for(&self, channel: &str, deadline: Instant) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidName {
                kind: "channel",
                value: channel.to_string(),
            });
        }

        let cmd = Command::with_args("wait-for", &[channel])?;
        let result = self.run_typed_until(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
            deadline,
        )?;
        result.check_success(cmd.name())?;
        return Ok(());
    }

    /// Wakes all waiters on the named channel (`wait-for -S`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidName`] for an invalid channel, or a command error if tmux
    /// rejects the signal.
    pub fn signal(&self, channel: &str) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidName {
                kind: "channel",
                value: channel.to_string(),
            });
        }

        let cmd = Command::with_args("wait-for", &["-S", channel])?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Acquires a named channel lock (`wait-for -L`), blocking until available.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid channel, a failed tmux command,
    /// or expiration of the caller's deadline.
    pub fn lock(&self, channel: &str, deadline: Instant) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidName {
                kind: "channel",
                value: channel.to_string(),
            });
        }

        let cmd = Command::with_args("wait-for", &["-L", channel])?;
        let result = self.run_typed_until(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
            deadline,
        )?;
        result.check_success(cmd.name())?;
        return Ok(());
    }

    /// Releases a previously locked channel (`wait-for -U`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidName`] for an invalid channel, or a command error if tmux
    /// rejects the unlock request.
    pub fn unlock(&self, channel: &str) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidName {
                kind: "channel",
                value: channel.to_string(),
            });
        }

        let cmd = Command::with_args("wait-for", &["-U", channel])?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Sources and executes commands from a file on the filesystem via `source-file`.
    ///
    /// # Errors
    ///
    /// Returns an error for a path with NUL, a missing file unless
    /// `opts.quiet` is set, or a tmux parse or execution failure.
    pub fn source_file(&self, path: &Path, opts: SourceOptions) -> Result<()> {
        if path.as_os_str().is_empty() || path == Path::new("-") {
            return Err(Error::InvalidArgument("invalid config path".to_string()));
        }

        let resolved = self.resolve_path(path);
        let mut args = Vec::new();

        if opts.parse_only {
            args.push("-n");
        }
        if opts.quiet {
            args.push("-q");
        }
        if opts.verbose {
            args.push("-v");
        }
        args.push("--");
        let mut cmd = Command::with_args("source-file", &args)?;
        cmd.arg_path(resolved)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        return Ok(());
    }

    /// Evaluates multiline tmux configuration text dynamically via `source-file -`.
    ///
    /// # Errors
    ///
    /// Returns an error if the text exceeds the input limit, tmux rejects a command,
    /// or writing to the tmux process fails.
    pub fn source_text(&self, text: &str, opts: SourceOptions) -> Result<()> {
        let mut args = Vec::new();

        if opts.parse_only {
            args.push("-n");
        }
        if opts.quiet {
            args.push("-q");
        }
        if opts.verbose {
            args.push("-v");
        }
        args.push("-");

        let cmd = Command::with_args("source-file", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: Some(text.as_bytes().to_vec()),
            },
        )?;

        return Ok(());
    }

    /// Evaluates a format condition and executes `then_cmd` or `else_cmd` accordingly via `if-shell -F`.
    ///
    /// # Errors
    ///
    /// Returns an error if a command cannot be serialized or tmux rejects the condition
    /// or the selected command.
    pub fn if_format(
        &self,
        condition: &str,
        then_cmd: &Command,
        else_cmd: Option<&Command>,
    ) -> Result<()> {
        let mut args = vec!["-F", condition];
        let then_str = then_cmd.to_control_line()?;
        args.push(&then_str);

        let else_str;

        if let Some(cmd) = else_cmd {
            else_str = cmd.to_control_line()?;
            args.push(&else_str);
        }

        let cmd = Command::with_args("if-shell", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        return Ok(());
    }

    /// Executes a shell command and runs `then_seq` on exit status zero or `else_seq` otherwise (`if-shell`).
    ///
    /// # Errors
    ///
    /// Returns an error if the shell command is empty or contains NUL, `then_seq` is empty,
    /// command serialization fails, or tmux rejects the invocation.
    pub fn if_shell(
        &self,
        shell_command: &str,
        then_seq: &CommandSequence,
        else_seq: Option<&CommandSequence>,
    ) -> Result<()> {
        if shell_command.is_empty() || !valid_string(shell_command) {
            return Err(Error::InvalidArgument("invalid shell command".to_string()));
        }
        if then_seq.commands().is_empty() {
            return Err(Error::InvalidArgument(
                "then command sequence must not be empty".to_string(),
            ));
        }

        let literal_cmd = literal_format(shell_command);
        let then_str = then_seq.to_command_text()?;
        let mut args = vec!["--", literal_cmd.as_str(), then_str.as_str()];
        let else_str;

        if let Some(seq) = else_seq
            && !seq.commands().is_empty()
        {
            else_str = seq.to_command_text()?;
            args.push(else_str.as_str());
        }

        let cmd = Command::with_args("if-shell", &args)?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        return Ok(());
    }

    /// Locks all clients attached to the server via `lock-server`.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux rejects `lock-server`.
    pub fn lock_screen(&self) -> Result<()> {
        let cmd = Command::new("lock-server")?;
        self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Executes a shell script or tmux commands via `run-shell`.
    ///
    /// # Errors
    ///
    /// Returns an error if the script or options contain NUL or tmux cannot execute the request.
    pub fn run_shell(&self, script: &str, mut opts: RunShellOptions) -> Result<CommandResult> {
        opts.dir = self.resolve_optional_path(opts.dir.as_deref());
        validate_run_shell(script, &opts)?;

        let escape_dir = if opts
            .dir
            .as_deref()
            .is_some_and(|dir| return dir.as_os_str().as_bytes().contains(&b'#'))
        {
            // tmux 3.8+ expands formats in run-shell -c; 3.7 passes -c literally.
            self.probe()?.version.at_least(3, 8)
        } else {
            false
        };

        let cmd = run_shell_command(script, &opts, escape_dir)?;
        return self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        );
    }
}

fn validate_run_shell(script: &str, opts: &RunShellOptions) -> Result<()> {
    if !valid_string(script) {
        return Err(Error::InvalidArgument(
            "run-shell script contains NUL".to_string(),
        ));
    }
    if let Some(dir) = &opts.dir
        && path_contains_nul(dir)
    {
        return Err(Error::InvalidArgument(
            "run-shell dir contains NUL".to_string(),
        ));
    }
    if let Some(target) = &opts.target
        && !valid_string(target)
    {
        return Err(Error::InvalidArgument(
            "run-shell target contains NUL".to_string(),
        ));
    }
    return Ok(());
}

fn format_delay_seconds(delay: Duration) -> String {
    let secs = delay.as_secs();
    let nanos = delay.subsec_nanos();
    if nanos == 0 {
        return secs.to_string();
    }
    let frac = format!("{nanos:09}");
    let trimmed = frac.trim_end_matches('0');

    return format!("{secs}.{trimmed}");
}

fn run_shell_command(script: &str, opts: &RunShellOptions, escape_dir: bool) -> Result<Command> {
    validate_run_shell(script, opts)?;

    let mut cmd = Command::new("run-shell")?;

    if opts.background {
        cmd.arg("-b")?;
    }
    if opts.tmux_commands {
        cmd.arg("-C")?;
    }
    if opts.include_stderr {
        cmd.arg("-E")?;
    }
    if let Some(delay) = opts.delay
        && !delay.is_zero()
    {
        cmd.arg("-d")?;
        cmd.arg(format_delay_seconds(delay))?;
    }
    if let Some(dir) = &opts.dir
        && !dir.as_os_str().is_empty()
    {
        cmd.arg("-c")?;
        if escape_dir {
            cmd.arg_path(literal_format_path(dir)?)?;
        } else {
            cmd.arg_path(dir)?;
        }
    }
    if let Some(target) = &opts.target
        && !target.is_empty()
    {
        cmd.arg("-t")?;
        cmd.arg(target)?;
    }
    cmd.arg("--")?;
    cmd.arg(literal_format(script))?;
    return Ok(cmd);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_shell_delay_formats_fractional_seconds() {
        for (delay, expected) in [
            (Duration::from_secs(2), "2"),
            (Duration::from_millis(250), "0.25"),
            (Duration::from_millis(1500), "1.5"),
            (Duration::from_nanos(1), "0.000000001"),
        ] {
            assert_eq!(format_delay_seconds(delay), expected);
        }
    }

    #[test]
    fn run_shell_dir_escaping_follows_version_flag() {
        let opts = RunShellOptions {
            dir: Some(PathBuf::from("/tmp/dir#{session_name}")),
            ..RunShellOptions::default()
        };

        let unescaped = run_shell_command("pwd", &opts, false).unwrap();
        let unescaped_args: Vec<_> = unescaped
            .args()
            .iter()
            .map(|arg| return arg.as_os_str().to_string_lossy().into_owned())
            .collect();
        let idx = unescaped_args
            .iter()
            .position(|a| return a == "-c")
            .unwrap();
        assert_eq!(unescaped_args[idx + 1], "/tmp/dir#{session_name}");

        let escaped = run_shell_command("pwd", &opts, true).unwrap();
        let escaped_args: Vec<_> = escaped
            .args()
            .iter()
            .map(|arg| return arg.as_os_str().to_string_lossy().into_owned())
            .collect();
        let idx = escaped_args.iter().position(|a| return a == "-c").unwrap();
        assert_eq!(escaped_args[idx + 1], "/tmp/dir#{a:35}{session_name}");
    }
}
