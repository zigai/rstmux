//! Internal handle representation with daemon provenance verification.

use crate::command::{Command, CommandResult, RunOptions, StartPolicy};
use crate::error::{Error, ObjectKind, Result};
use crate::server::{Server, ServerIdentity};

/// An internal handle wrapping an object ID with verified daemon provenance.
#[derive(Debug, Clone)]
pub(crate) struct Handle {
    server: Server,
    origin: ServerIdentity,
    id: String,
    kind: ObjectKind,
}

impl Handle {
    /// Constructs a new [`Handle`] bound to the given server and origin daemon identity.
    #[must_use]
    pub(crate) fn new(
        server: Server,
        origin: ServerIdentity,
        id: impl Into<String>,
        kind: ObjectKind,
    ) -> Self {
        return Self {
            server,
            origin,
            id: id.into(),
            kind,
        };
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub(crate) fn server(&self) -> &Server {
        return &self.server;
    }

    /// Returns the daemon origin identity at the time this handle was created.
    #[expect(
        dead_code,
        reason = "internal handle accessor preserved for API completeness"
    )]
    #[must_use]
    pub(crate) fn origin(&self) -> &ServerIdentity {
        return &self.origin;
    }

    #[expect(
        dead_code,
        reason = "internal handle accessor preserved for API completeness"
    )]
    #[must_use]
    pub(crate) fn id(&self) -> &str {
        return &self.id;
    }

    #[expect(
        dead_code,
        reason = "internal handle accessor preserved for API completeness"
    )]
    #[must_use]
    pub(crate) const fn kind(&self) -> ObjectKind {
        return self.kind;
    }

    /// Verifies that the tmux daemon instance currently listening matches this handle's origin.
    pub(crate) fn check(&self) -> Result<()> {
        if let Some(bound) = self.server.bound_identity() {
            if bound != &self.origin {
                return Err(Error::ServerChanged);
            }
            return Ok(());
        }

        let current = self.server.probe()?;
        if current.identity != self.origin {
            return Err(Error::ServerChanged);
        }

        return Ok(());
    }

    /// Dispatches a command operation against this handle's target after verifying provenance.
    pub(crate) fn act(&self, cmd_name: &str, args: &[impl AsRef<str>]) -> Result<CommandResult> {
        self.check()?;

        let cmd = Command::new(cmd_name, args)?;
        let res = self.server.run_with(
            cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        if res.exit_code != Some(0) {
            let stderr = res.stderr_string().unwrap_or_default();
            if stderr.contains("session not found")
                || stderr.contains("no such window")
                || stderr.contains("pane not found")
                || stderr.contains("can't find client")
                || stderr.contains("can't find window")
                || stderr.contains("can't find pane")
            {
                return Err(Error::NotFound(self.id.clone()));
            }

            return Err(Error::CommandFailed {
                command: cmd_name.to_string(),
                exit_code: res.exit_code,
                stderr,
            });
        }

        return Ok(res);
    }
}
