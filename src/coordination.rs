//! Synchronization channels (`wait-for`), source files, format conditions, and shell scripts.

use std::path::Path;
use std::time::Instant;

use crate::command::{Command, CommandResult, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::literal_format;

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

/// Execution mode for [`Server::run_shell`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShellMode {
    /// Executes synchronously in the foreground and waits for output (default).
    #[default]
    Foreground,
    /// Executes asynchronously in the background (`-b` flag).
    Background,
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
        cmd.arg_path(path)?;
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

    /// Executes a shell script via `run-shell`.
    ///
    /// # Errors
    ///
    /// Returns an error if the script contains NUL or tmux cannot execute the request.
    pub fn run_shell(&self, script: &str, mode: ShellMode) -> Result<CommandResult> {
        let mut args = Vec::new();

        if mode == ShellMode::Background {
            args.push("-b");
        }

        let script = literal_format(script);
        args.extend(["--", script.as_str()]);

        let cmd = Command::with_args("run-shell", &args)?;
        return self.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        );
    }
}
