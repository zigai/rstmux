//! Test fixtures providing isolated, private tmux servers for tests.

use std::env;
use std::fs;
use std::ops::Deref;
use std::path::PathBuf;

use tempfile::TempDir;

use crate::command::{Command, RunOptions, StartPolicy};
use crate::config::{Config, Limits, LogLevel, Socket, Utf8Mode};
use crate::create::{NewSessionOptions, Program, Size};
use crate::error::{Error, Result};
use crate::server::Server;

/// An isolated, real tmux daemon fixture with an initial session named `"fixture"`.
///
/// Automatically kills the daemon and removes the socket on [`Drop`].
#[derive(Debug)]
pub struct TmuxTestServer {
    server: Server,
    _dir: TempDir,
}

impl TmuxTestServer {
    /// Starts an isolated tmux daemon on a private socket in a temporary directory.
    pub fn new() -> Result<Self> {
        let dir = TempDir::new().map_err(Error::Io)?;
        let socket_path = dir.path().join("s");
        let config_file = dir.path().join("tmux.conf");

        fs::write(&config_file, b"").map_err(Error::Io)?;

        let mut env = Vec::new();
        if let Ok(p) = env::var("PATH") {
            env.push(format!("PATH={p}"));
        }
        env.push(format!("HOME={}", dir.path().display()));
        env.push("SHELL=/bin/sh".to_string());
        env.push("TERM=xterm-256color".to_string());
        env.push("LC_ALL=C.UTF-8".to_string());

        let binary = env::var("TMUX_TEST_BINARY")
            .ok()
            .map_or_else(|| return PathBuf::from("tmux"), PathBuf::from);

        let config = Config {
            binary,
            socket: Some(Socket::Path(socket_path)),
            config_file: Some(config_file),
            env: Some(env),
            dir: Some(dir.path().to_path_buf()),
            limits: Limits::default(),
            utf8: Utf8Mode::Default,
            colors_256: false,
            terminal_features: Vec::new(),
            log_level: LogLevel::None,
            login_shell: false,
        };

        let server = Server::new(config)?;
        // Owning the fixture before starting tmux lets Drop stop a daemon whose
        // initial session could not be created.
        let fixture = Self { server, _dir: dir };
        fixture.server.new_session(
            NewSessionOptions::default()
                .name("fixture")
                .program(Program::exec("/bin/sh"))
                .size(Size {
                    width: 100,
                    height: 30,
                }),
        )?;

        return Ok(fixture);
    }

    /// Returns a reference to the underlying [`Server`].
    #[must_use]
    pub fn server(&self) -> &Server {
        return &self.server;
    }
}

impl Deref for TmuxTestServer {
    type Target = Server;
    fn deref(&self) -> &Self::Target {
        return &self.server;
    }
}

impl Drop for TmuxTestServer {
    fn drop(&mut self) {
        // The socket lives in this fixture's private directory, so whatever daemon
        // answers on it belongs to the fixture; no PID can be reused onto it.
        if let Ok(command) = Command::new("kill-server") {
            let _ = self.server.run_with(
                &command,
                RunOptions {
                    start: StartPolicy::ExistingOnly,
                    input: None,
                },
            );
        }
    }
}
