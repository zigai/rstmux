//! Interactive terminal attachment, foreground server, and prepared process execution.

use std::path::PathBuf;
use std::process::{Child, Command as StdCommand, ExitStatus};

use crate::command::{Command, CommandResult};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::handles::SessionId;
use crate::server::{Server, Transport};
use crate::wire::{literal_format_path, valid_string};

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
///
/// Connection-lifetime-bound servers do not support prepared commands: exposing
/// the native command would allow execution after the connection has closed.
#[derive(Debug)]
pub struct PreparedCommand {
    cmd: StdCommand,
    server: Server,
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
        self.server.check_lifetime()?;
        return self.cmd.spawn().map_err(Error::Io);
    }

    /// Spawns the prepared process and waits for its completion.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if spawning or waiting for the process fails.
    /// A nonzero exit status is returned, not treated as an error.
    pub fn status(&mut self) -> Result<ExitStatus> {
        self.server.check_lifetime()?;
        return self.cmd.status().map_err(Error::Io);
    }
}

fn require_subprocess(server: &Server) -> Result<()> {
    if server.transport() == Transport::Control {
        return Err(Error::TransportUnsupported("prepared process".to_string()));
    }
    if server.observation_generation().is_some() {
        return Err(Error::TransportUnsupported(
            "prepared or root-shell process on a connection-bound server".to_string(),
        ));
    }
    return server.check_lifetime();
}

impl Server {
    /// Prepares a command invocation that attaches an interactive terminal client to a session.
    ///
    /// # Errors
    ///
    /// Returns an error if the optional working directory contains NUL.
    pub fn prepare_attach(
        &self,
        session_id: &SessionId,
        opts: AttachOptions,
    ) -> Result<PreparedCommand> {
        require_subprocess(self)?;
        let mut full_args = self.base_args(StartPolicy::ExistingOnly);
        full_args.push("attach-session".into());
        full_args.push("-t".into());
        full_args.push(session_id.as_str().into());

        if opts.read_only {
            full_args.push("-r".into());
        }
        if opts.preserve_env {
            full_args.push("-E".into());
        }
        if opts.detach_others {
            full_args.push("-d".into());
        }
        if opts.sighup_parent {
            full_args.push("-x".into());
        }
        if let Some(d) = &opts.dir {
            let resolved = self.resolve_path(d);

            full_args.push("-c".into());
            full_args.push(literal_format_path(&resolved)?.into_os_string());
        }
        if !opts.flags.is_empty() {
            full_args.push("-f".into());
            full_args.push(opts.flags.join(",").into());
        }

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand {
            cmd: std_cmd,
            server: self.clone(),
        });
    }

    /// Prepares an interactive terminal invocation with a specific command.
    ///
    /// # Errors
    ///
    /// Returns an error on control or connection-bound servers; spawn errors are
    /// reported when the returned command is started.
    pub fn prepare_terminal(&self, cmd: &Command) -> Result<PreparedCommand> {
        require_subprocess(self)?;
        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.extend(cmd.wire_args());

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand {
            cmd: std_cmd,
            server: self.clone(),
        });
    }

    /// Prepares a default client invocation (honoring `default-client-command` if configured).
    ///
    /// # Errors
    ///
    /// Returns an error on control or connection-bound servers; spawn errors are
    /// reported when the returned command is started.
    pub fn prepare_default_terminal(&self) -> Result<PreparedCommand> {
        require_subprocess(self)?;
        let full_args = self.base_args(StartPolicy::AllowStart);

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand {
            cmd: std_cmd,
            server: self.clone(),
        });
    }

    /// Prepares a foreground server process that does not daemonize (`tmux -D`).
    ///
    /// # Errors
    ///
    /// Returns an error on control or connection-bound servers; spawn errors are
    /// reported when the returned command is started.
    pub fn prepare_foreground_server(&self) -> Result<PreparedCommand> {
        require_subprocess(self)?;
        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.insert(0, "-D".into());

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand {
            cmd: std_cmd,
            server: self.clone(),
        });
    }

    /// Prepares root shell execution (`tmux -c shell-command`).
    ///
    /// # Errors
    ///
    /// Returns an error if the shell command contains NUL.
    pub fn prepare_root_shell(&self, shell_command: &str) -> Result<PreparedCommand> {
        require_subprocess(self)?;

        if !valid_string(shell_command) {
            return Err(Error::InvalidArgument(
                "shell command contains NUL".to_string(),
            ));
        }

        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.push("-c".into());
        full_args.push(shell_command.into());

        let std_cmd = self.prepare_std_command(&full_args);

        return Ok(PreparedCommand {
            cmd: std_cmd,
            server: self.clone(),
        });
    }

    /// Executes root shell execution (`tmux -c shell-command`) and captures output.
    ///
    /// # Errors
    ///
    /// Returns an error if the shell command contains NUL or process execution fails.
    pub fn run_root_shell(&self, shell_command: &str) -> Result<CommandResult> {
        require_subprocess(self)?;

        if !valid_string(shell_command) {
            return Err(Error::InvalidArgument(
                "shell command contains NUL".to_string(),
            ));
        }

        let mut full_args = self.base_args(StartPolicy::AllowStart);
        full_args.push("-c".into());
        full_args.push(shell_command.into());

        return self.execute_args(&full_args, None);
    }
}
