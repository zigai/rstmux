//! Synchronization channels (`wait-for`), source files, format conditions, and shell scripts.

use std::path::Path;

use crate::command::{Command, CommandResult, RunOptions, StartPolicy};
use crate::error::{Error, Result};
use crate::server::Server;
use crate::wire::valid_string;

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

fn valid_channel_name(s: &str) -> bool {
    return !s.is_empty()
        && s.chars()
            .all(|c| return c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
}

impl Server {
    /// Blocks until a signal is received on the named channel via `wait-for`.
    pub fn wait_for(&self, channel: &str) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidArgument(format!(
                "invalid channel name: {channel:?}"
            )));
        }

        let cmd = Command::new("wait-for", &[channel])?;
        self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Wakes all waiters on the named channel (`wait-for -S`).
    pub fn signal(&self, channel: &str) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidArgument(format!(
                "invalid channel name: {channel:?}"
            )));
        }

        let cmd = Command::new("wait-for", &["-S", channel])?;
        self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Acquires a named channel lock (`wait-for -L`), blocking until available.
    pub fn lock(&self, channel: &str) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidArgument(format!(
                "invalid channel name: {channel:?}"
            )));
        }

        let cmd = Command::new("wait-for", &["-L", channel])?;
        self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Releases a previously locked channel (`wait-for -U`).
    pub fn unlock(&self, channel: &str) -> Result<()> {
        if !valid_channel_name(channel) {
            return Err(Error::InvalidArgument(format!(
                "invalid channel name: {channel:?}"
            )));
        }

        let cmd = Command::new("wait-for", &["-U", channel])?;
        self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Sources and executes commands from a file on the filesystem via `source-file`.
    pub fn source_file(&self, path: &Path, opts: SourceOptions) -> Result<()> {
        let path_str = path.to_string_lossy();
        if !valid_string(&path_str) {
            return Err(Error::InvalidArgument("path contains NUL".to_string()));
        }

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
        args.push(&path_str);

        let cmd = Command::new("source-file", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "source-file".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        return Ok(());
    }

    /// Evaluates multiline tmux configuration text dynamically via `source-file -`.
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

        let cmd = Command::new("source-file", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: Some(text.as_bytes().to_vec()),
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "source-file".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        return Ok(());
    }

    /// Evaluates a format condition and executes then_cmd or else_cmd accordingly via `if-shell -F`.
    pub fn if_format(
        &self,
        condition: &str,
        then_cmd: &Command,
        else_cmd: Option<&Command>,
    ) -> Result<()> {
        let mut args = vec!["-F", condition];
        let then_str = then_cmd.wire_args().join(" ");
        args.push(&then_str);

        let else_str;
        if let Some(cmd) = else_cmd {
            else_str = cmd.wire_args().join(" ");
            args.push(&else_str);
        }

        let cmd = Command::new("if-shell", &args)?;
        let res = self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            return Err(Error::CommandFailed {
                command: "if-shell".to_string(),
                exit_code: res.exit_code,
                stderr: res.stderr_string().unwrap_or_default(),
            });
        }

        return Ok(());
    }

    /// Executes a shell script via `run-shell`.
    pub fn run_shell(&self, script: &str, background: bool) -> Result<CommandResult> {
        let mut args = Vec::new();
        if background {
            args.push("-b");
        }
        args.push(script);

        let cmd = Command::new("run-shell", &args)?;
        return self.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        );
    }
}
