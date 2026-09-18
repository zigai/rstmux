//! Interactive terminal attachment, foreground server, and prepared process execution.

use std::env;
use std::path::PathBuf;
use std::process::{Child, Command as StdCommand, ExitStatus};

use crate::command::{Command, CommandResult};
use crate::error::{Error, Result};
use crate::handles::SessionID;
use crate::server::Server;
use crate::wire::valid_string;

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
    pub fn spawn(&mut self) -> Result<Child> {
        return self.cmd.spawn().map_err(Error::Io);
    }

    /// Spawns the prepared process and waits for its completion.
    pub fn status(&mut self) -> Result<ExitStatus> {
        return self.cmd.status().map_err(Error::Io);
    }
}

impl Server {
    /// Prepares a command invocation that attaches an interactive terminal client to a session.
    pub fn prepare_attach(
        &self,
        session_id: &SessionID,
        opts: AttachOptions,
    ) -> Result<PreparedCommand> {
        let mut full_args = self.base_args(false);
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
        if let Some(d) = opts.dir {
            let path_str = d.to_string_lossy();
            if !valid_string(&path_str) {
                return Err(Error::InvalidArgument("dir contains NUL".to_string()));
            }
            full_args.push("-c".to_string());
            full_args.push(path_str.to_string());
        }
        if !opts.flags.is_empty() {
            full_args.push("-f".to_string());
            full_args.push(opts.flags.join(","));
        }

        let mut std_cmd = StdCommand::new(self.inner_binary());
        std_cmd.args(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares an interactive terminal invocation with a specific command.
    pub fn prepare_terminal(&self, cmd: &Command) -> Result<PreparedCommand> {
        let mut full_args = self.base_args(true);
        full_args.extend(cmd.wire_args());

        let mut std_cmd = StdCommand::new(self.inner_binary());
        std_cmd.args(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares a default client invocation (honoring `default-client-command` if configured).
    pub fn prepare_default_terminal(&self) -> Result<PreparedCommand> {
        let full_args = self.base_args(true);

        let mut std_cmd = StdCommand::new(self.inner_binary());
        std_cmd.args(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares a foreground server process that does not daemonize (`tmux -D`).
    pub fn prepare_foreground_server(&self) -> Result<PreparedCommand> {
        let mut full_args = self.base_args(true);
        full_args.insert(0, "-D".to_string());

        let mut std_cmd = StdCommand::new(self.inner_binary());
        std_cmd.args(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Prepares root shell execution (`tmux -c shell-command`).
    pub fn prepare_root_shell(&self, shell_command: &str) -> Result<PreparedCommand> {
        if !valid_string(shell_command) {
            return Err(Error::InvalidArgument(
                "shell command contains NUL".to_string(),
            ));
        }

        let mut full_args = self.base_args(true);
        full_args.push("-c".to_string());
        full_args.push(shell_command.to_string());

        let mut std_cmd = StdCommand::new(self.inner_binary());
        std_cmd.args(&full_args);

        return Ok(PreparedCommand { cmd: std_cmd });
    }

    /// Executes root shell execution (`tmux -c shell-command`) and captures output.
    pub fn run_root_shell(&self, shell_command: &str) -> Result<CommandResult> {
        if !valid_string(shell_command) {
            return Err(Error::InvalidArgument(
                "shell command contains NUL".to_string(),
            ));
        }

        let mut full_args = self.base_args(true);
        full_args.push("-c".to_string());
        full_args.push(shell_command.to_string());

        let mut prep = self.prepare_root_shell(shell_command)?;
        let output = prep.command_mut().output().map_err(Error::Io)?;

        return Ok(CommandResult {
            stdout: output.stdout,
            stderr: output.stderr,
            exit_code: output.status.code(),
        });
    }

    fn inner_binary(&self) -> PathBuf {
        let limits = self.limits();
        let _ = limits;
        let p = env::var("TMUX_TEST_BINARY").ok().map(PathBuf::from);
        return p.unwrap_or_else(|| return PathBuf::from("tmux"));
    }
}
