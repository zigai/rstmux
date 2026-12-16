//! Test fixtures providing isolated, private tmux servers for tests.

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::ops::Deref;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::command::{Command, RunOptions};
use crate::config::{Config, Socket, StartPolicy};
use crate::create::{NewSessionOptions, Program, Size};
use crate::error::{Error, Result};
use crate::executor::OperationBudget;
use crate::server::{Server, ServerIdentity};

mod ownership;

use ownership::OwnedProcess;

/// An isolated, real tmux daemon fixture with an initial session named `"fixture"`.
///
/// Call [`Self::close`] to observe cleanup failures. Drop performs bounded best-effort
/// cleanup and retains the private directory if process exit cannot be established.
#[derive(Debug)]
pub struct TmuxTestServer {
    server: Server,
    dir: Option<TempDir>,
    directory: PathBuf,
    token: String,
    baseline: Option<ownership::Baseline>,
    processes: Vec<OwnedProcess>,
    identity: Option<ServerIdentity>,
    removed: bool,
}

impl TmuxTestServer {
    /// Starts an isolated tmux daemon on a private socket in a temporary directory.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if the directory or configuration file cannot be created,
    /// or a tmux error if the initial session cannot start.
    pub fn new() -> Result<Self> {
        let mut environment: HashMap<OsString, OsString> = HashMap::new();

        if let Some(path) = env::var_os("PATH") {
            environment.insert("PATH".into(), path);
        }
        environment.insert("SHELL".into(), "/bin/sh".into());
        environment.insert("TERM".into(), "xterm-256color".into());
        #[cfg(target_os = "macos")]
        let default_locale = "en_US.UTF-8";
        #[cfg(not(target_os = "macos"))]
        let default_locale = "C.UTF-8";
        environment.insert("LC_ALL".into(), default_locale.into());
        let binary = env::var_os("TMUX_TEST_BINARY")
            .map_or_else(|| return PathBuf::from("tmux"), PathBuf::from);
        // Resolve binary/configuration errors before starting any daemon.
        let validated = Server::new(Config {
            binary,
            env: Some(environment),
            ..Config::default()
        })?;
        let cache = match env::var_os("XDG_CACHE_HOME").filter(|value| return !value.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(env::var_os("HOME").ok_or_else(|| {
                return Error::Io(io::Error::new(
                    io::ErrorKind::NotFound,
                    "fixture cache requires HOME or XDG_CACHE_HOME",
                ));
            })?)
            .join(".cache"),
        };
        let cache = if cache.is_absolute() {
            cache
        } else {
            env::current_dir().map_err(Error::Io)?.join(cache)
        };
        let cache = cache.join("rstmux-tests");
        fs::create_dir_all(&cache).map_err(Error::Io)?;
        let dir = tempfile::Builder::new()
            .prefix("f")
            .tempdir_in(cache)
            .map_err(Error::Io)?;
        let directory = dir.path().to_path_buf();
        let config_file = directory.join("c");
        fs::write(&config_file, b"").map_err(Error::Io)?;

        // A pre-token snapshot distinguishes unrelated pre-existing processes
        // whose environments this user is not permitted to inspect.
        let baseline = ownership::Baseline::snapshot().ok();
        let mut random = [0_u8; 16];
        getrandom::fill(&mut random).map_err(|error| return Error::Io(io::Error::other(error)))?;
        let token = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let mut config = validated.frozen_config().clone();
        config.socket = Some(Socket::Path(directory.join("s")));
        config.config_file = Some(config_file);
        config.dir = Some(directory.clone());
        let fixture_env = config.env.as_mut().ok_or_else(|| {
            return Error::Inconsistent("fixture configuration has no frozen environment".into());
        })?;
        fixture_env.insert("HOME".into(), directory.as_os_str().to_owned());
        fixture_env.insert("TMUX_FIXTURE_ID".into(), token.clone().into());

        let server = Server::new(config)?;
        let mut fixture = Self {
            server,
            dir: Some(dir),
            directory,
            token,
            baseline,
            processes: Vec::new(),
            identity: None,
            removed: false,
        };

        let startup = fixture.server.new_session(
            NewSessionOptions::default()
                .name("fixture")
                .program(Program::exec("/bin/sh"))
                .size(Size {
                    width: 100,
                    height: 30,
                }),
        );
        if let Err(primary) = startup {
            return match fixture.close() {
                Ok(()) => Err(primary),
                Err(cleanup) => Err(Error::Cleanup {
                    primary: Box::new(primary),
                    cleanup: Box::new(cleanup),
                }),
            };
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let acquisition = OperationBudget::until(fixture.server.limits(), deadline)
            .and_then(|budget| return fixture.server.probe_budget(&budget))
            .map(|info| {
                fixture.identity = Some(info.identity);
                // Unavailable ownership evidence must not authorize cleanup.
                drop(fixture.capture(deadline));
            });
        if let Err(primary) = acquisition {
            return match fixture.close() {
                Ok(()) => Err(primary),
                Err(cleanup) => Err(Error::Cleanup {
                    primary: Box::new(primary),
                    cleanup: Box::new(cleanup),
                }),
            };
        }
        return Ok(fixture);
    }

    /// Stops fixture-owned processes and removes the private directory.
    ///
    /// Cleanup waits up to five seconds for graceful exit, then up to two seconds
    /// for proven-owned stragglers. An unsuccessful call retains ownership evidence
    /// and the directory so a later call can finish cleanup.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ShutdownIncomplete`] when ownership or process exit cannot
    /// be established, or an I/O error when directory removal fails.
    pub fn close(&mut self) -> Result<()> {
        if self.removed {
            return Ok(());
        }
        let graceful = Instant::now() + Duration::from_secs(5);

        if self.graceful(graceful) {
            return self.remove_directory();
        }
        let force = Instant::now() + Duration::from_secs(2);
        self.force(force)?;
        return self.remove_directory();
    }

    fn capture(&mut self, deadline: Instant) -> Result<bool> {
        self.processes
            .retain(|process| return process.is_alive().unwrap_or(true));
        let baseline = self.baseline.as_ref().ok_or(Error::ShutdownIncomplete)?;
        let sweep = ownership::sweep(baseline, &self.token, deadline).map_err(Error::Io)?;
        let mut complete = sweep.complete;
        for process in sweep.processes {
            let mut duplicate = false;
            self.processes.retain(|known| {
                if known.pid() != process.pid() {
                    return true;
                }
                match known.is_alive() {
                    Ok(true) => {
                        duplicate = true;
                        return true;
                    }
                    Ok(false) => return false,
                    Err(_) => {
                        complete = false;
                        return true;
                    }
                }
            });
            if !duplicate {
                self.processes.push(process);
            }
        }

        return Ok(complete);
    }

    fn request_shutdown(&mut self, deadline: Instant) -> Result<bool> {
        let budget = OperationBudget::until(self.server.limits(), deadline)?;
        let info = match self.server.probe_budget(&budget) {
            Ok(info) => info,
            Err(error) if matches!(error.root_cause(), Error::NoServer) => return Ok(true),
            Err(_) => return Ok(false),
        };
        // A private pathname alone is not ownership evidence.
        #[cfg(target_os = "linux")]
        if !self.processes.iter().any(|process| {
            return process.pid() == info.identity.pid && matches!(process.is_alive(), Ok(true));
        }) {
            match ownership::acquire(info.identity.pid, &self.token) {
                Ok(Some(process)) => self.processes.push(process),
                Ok(None) => return Ok(false),
                // If proc or pidfds are unavailable, the initial daemon can
                // still receive an identity-guarded socket shutdown. No PID
                // signal or successful cleanup is inferred from this fallback.
                Err(_) if self.identity.as_ref() == Some(&info.identity) => {}
                Err(_) => return Ok(false),
            }
        }
        #[cfg(not(target_os = "linux"))]
        if self.identity.as_ref() != Some(&info.identity) {
            return Ok(false);
        }
        self.identity = Some(info.identity.clone());
        let bound = self.server.with_bound_identity(info.identity);
        let command = Command::new("kill-server")?;
        let result = bound.run_typed_budget(
            &command,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
            &budget,
        );

        // Exit and replacement are resolved by the next ownership sweep/probe.
        if let Ok(result) = result {
            drop(result.check_success("kill-server"));
        }
        return Ok(false);
    }

    fn graceful(&mut self, deadline: Instant) -> bool {
        while Instant::now() < deadline {
            let complete = self.capture(deadline).unwrap_or(false);
            let absent = self.request_shutdown(deadline).unwrap_or(false);

            if complete && absent && self.processes.is_empty() {
                return true;
            }
            Self::pause(deadline);
        }
        return false;
    }

    fn force(&mut self, deadline: Instant) -> Result<()> {
        while Instant::now() < deadline {
            let complete = self.capture(deadline).unwrap_or(false);
            for process in &self.processes {
                process.kill().map_err(Error::Io)?;
            }
            let absent = self.request_shutdown(deadline).unwrap_or(false);

            if complete && absent && self.processes.is_empty() {
                return Ok(());
            }
            Self::pause(deadline);
        }
        return Err(Error::ShutdownIncomplete);
    }

    fn pause(deadline: Instant) {
        if let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            thread::sleep(remaining.min(Duration::from_millis(20)));
        }
    }

    fn remove_directory(&mut self) -> Result<()> {
        match fs::remove_dir_all(&self.directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(Error::Io(error)),
        }
        if let Some(dir) = self.dir.take() {
            let _retained = dir.keep();
        }
        self.removed = true;
        return Ok(());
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
        if self.removed {
            return;
        }
        // Unlike explicit close, Drop has one two-second total budget. Reserve
        // most of it for pidfd termination even when a stopped daemon cannot reply.
        let deadline = Instant::now() + Duration::from_secs(2);
        let graceful = Instant::now() + Duration::from_millis(500);
        let cleaned = self.graceful(graceful) || self.force(deadline).is_ok();

        if cleaned && self.remove_directory().is_ok() {
            return;
        }
        if let Some(dir) = self.dir.take() {
            let path = dir.keep();
            // Drop is the terminal, best-effort diagnostic boundary; a broken
            // stderr must not panic or undo retention of the private directory.
            drop(writeln!(
                io::stderr(),
                "rstmux fixture cleanup incomplete; retained {}",
                path.display()
            ));
        }
    }
}
