//! Interactive terminal attachment, foreground server, and prepared process execution.

use std::path::PathBuf;
use std::process::{Child, Command as StdCommand, ExitStatus};

use crate::command::{Command, CommandResult};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::handles::SessionId;
use crate::server::Server;
use crate::wire::{literal_format, path_to_str, valid_string};

/// Options for attaching an interactive terminal client to a session via `attach-session`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "represents 1:1 native tmux boolean CLI flags"
)]
pub struct AttachOptions {
    /// Attach in read-only mode (`-r` flag).
    pub read_only: bool,
    /// Preserve client environment rather than updating it (`-E` flag).
    pub preserve_env: bool,
    /// Detach any other clients attached to this session (`-d` flag).
    pub detach_others: bool,
    /// Send SIGHUP to the parent process on detach (`-x` flag).
    pub sighup_parent: bool,
    /// Client working directory (`-c` flag).
    pub dir: Option<PathBuf>,
    /// Client flags (`-f` flag, e.g. "waitexit").
    pub flags: Vec<String>,
}

/// A configured, unstarted tmux subprocess prepared for caller-owned terminal attachment or execution.
///
/// Uses the server's binary, environment, and working directory. The caller owns the
/// process lifecycle; server resource limits do not apply to prepared commands.
#[derive(Debug)]
pub struct PreparedCommand {
    cmd: StdCommand,
}

impl PreparedCommand {
    /// Returns a mutable reference to the underlying [`std::process::Command`].
    pub fn command_mut(&mut self) -> &mut StdCommand {
        return &mut self.cmd;
    }

    /// Spawns the prepared process.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if the process cannot be spawned.
    pub fn spawn(&mut self) -> Result<Child> {
        return Ok(self.cmd.spawn()?);
    }

    /// Spawns the prepared process and waits for its completion.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if spawning or waiting for the process fails.
    /// A nonzero exit status is returned, not treated as an error.
    pub fn status(&mut self) -> Result<ExitStatus> {
        return Ok(self.cmd.status()?);
    }
}

impl Server {
    /// Prepares a command invocation that attaches an interactive terminal client to a session.
    ///
    /// # Errors
    ///
    /// Returns an error if the optional working directory is not UTF-8 or contains NUL.
    pub fn prepare_attach(
        &self,
        session_id: &SessionId,
        opts: AttachOptions,
    ) -> Result<PreparedCommand> {
        let mut full_args = self.base_args(StartPolicy::ExistingOnly);
        full_args.push("attach-session".to_string());
        full_args.push("-t".to_string());
        full_args.push(session_id.as_str().to_string());

        if opts.read_only {
            full_args.push("-r".to_string());
        }
        if opts.preserve_env {
            full_args.push("-E".to_string());
        }
        if opts.detach_others {
            full_args.push("-d".to_string());
        }
        if opts.sighup_parent {
            full_args.push("-x".to_string());
        }
        if let Some(d) = &opts.dir {
            let path_str = path_to_str(d, "dir")?;

            full_args.push("-c".to_string());
            full_args.push(literal_format(path_str));
        }
        if !opts.flags.is_empty() {
            full_args.push("-f".to_string());
            full_args.push(opts.flags.join(","));
        }

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares an interactive terminal invocation with a specific command.
    ///
    /// # Errors
    ///
    /// This preparation currently has no failure path; spawn errors are reported
    /// when the returned command is started.
    pub fn prepare_terminal(&self, cmd: &Command) -> Result<PreparedCommand> {
        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.extend(cmd.wire_args());

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares a default client invocation (honoring `default-client-command` if configured).
    ///
    /// # Errors
    ///
    /// This preparation currently has no failure path; spawn errors are reported
    /// when the returned command is started.
    pub fn prepare_default_terminal(&self) -> Result<PreparedCommand> {
        let full_args = self.base_args(StartPolicy::AllowStart);

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares a foreground server process that does not daemonize (`tmux -D`).
    ///
    /// # Errors
    ///
    /// This preparation currently has no failure path; spawn errors are reported
    /// when the returned command is started.
    pub fn prepare_foreground_server(&self) -> Result<PreparedCommand> {
        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.insert(0, "-D".to_string());

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares root shell execution (`tmux -c shell-command`).
    ///
    /// # Errors
    ///
    /// Returns an error if the shell command contains NUL.
    pub fn prepare_root_shell(&self, shell_command: &str) -> Result<PreparedCommand> {
        if !valid_string(shell_command) {
            return Err(Error::InvalidArgument(
                "shell command contains NUL".to_string(),
            ));
        }

        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.push("-c".to_string());
        full_args.push(shell_command.to_string());

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Executes root shell execution (`tmux -c shell-command`) and captures output.
    ///
    /// # Errors
    ///
    /// Returns an error if the shell command contains NUL or process execution fails.
    pub fn run_root_shell(&self, shell_command: &str) -> Result<CommandResult> {
        if !valid_string(shell_command) {
            return Err(Error::InvalidArgument(
                "shell command contains NUL".to_string(),
            ));
        }

        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.push("-c".to_string());
        full_args.push(shell_command.to_string());

        return self.execute_args(&full_args, None);
    }
}
