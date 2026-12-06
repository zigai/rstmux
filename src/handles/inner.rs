//! Internal handle representation with daemon provenance verification.

use crate::command::{Command, CommandArg, CommandResult, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Effect, Error, ObjectKind, Outcome, Result};
use crate::executor::OperationBudget;
use crate::guard::{self, ClientCheck, LinkCheck, format_bytes};
use crate::server::{ReplyMode, Server, ServerIdentity, Transport};
use crate::wire::{expressions_format, parse_records, valid_string};
use std::time::Instant;

/// An internal handle bound to the daemon instance that created or resolved its object.
#[derive(Debug, Clone)]
pub(crate) struct Handle {
    server: Server,
    origin: ServerIdentity,
    link: Option<LinkCheck>,
    client: Option<ClientCheck>,
}

impl Handle {
    /// Constructs a [`Handle`] bound to the given server and origin daemon identity.
    #[must_use]
    pub(crate) const fn new(server: Server, origin: ServerIdentity) -> Self {
        return Self {
            server,
            origin,
            link: None,
            client: None,
        };
    }

    /// Probes the daemon once and binds a handle to its identity.
    pub(crate) fn probe(server: Server) -> Result<Self> {
        let origin = server.probe()?.identity;
        return Ok(Self::new(server, origin));
    }

    /// Additionally requires `link`'s window to occupy its slot for every action.
    #[must_use]
    pub(crate) fn with_link(mut self, link: LinkCheck) -> Self {
        self.link = Some(link);
        return self;
    }

    /// Additionally requires `client` to match its expected identity for every action.
    #[must_use]
    pub(crate) fn with_client(mut self, client: ClientCheck) -> Self {
        self.client = Some(client);
        return self;
    }

    /// Returns a handle to another object on the same verified daemon.
    ///
    /// Objects reported by a guarded command belong to the origin daemon, so they
    /// need no probe of their own.
    #[must_use]
    pub(crate) fn sibling(&self) -> Self {
        return Self::new(self.server.clone(), self.origin.clone());
    }

    /// Returns the daemon identity every action on this handle is guarded by.
    #[must_use]
    pub(crate) const fn origin(&self) -> &ServerIdentity {
        return &self.origin;
    }

    /// Returns a server whose typed operations are guarded by this handle's identity.
    #[must_use]
    pub(crate) fn bound_server(&self) -> Server {
        return self.server.with_bound_identity(self.origin.clone());
    }

    /// Returns the underlying server handle.
    #[must_use]
    pub(crate) const fn server(&self) -> &Server {
        return &self.server;
    }

    pub(crate) fn same_origin(&self, server: &Server) -> bool {
        return self.server.endpoint() == server.endpoint()
            && server
                .bound_identity()
                .is_none_or(|identity| return identity == &self.origin)
            && self.server.observation_generation() == server.observation_generation();
    }

    pub(crate) fn guards(&self) -> guard::GuardSet {
        let mut guards = guard::GuardSet::new(&self.origin);

        // A handle contains at most one check of each kind.
        if let Some(link) = &self.link {
            #[expect(
                clippy::expect_used,
                reason = "guards starts with no links, so its sole link cannot conflict"
            )]
            guards
                .add_link(link)
                .expect("a single link cannot conflict");
        }
        if let Some(client) = &self.client {
            #[expect(
                clippy::expect_used,
                reason = "guards starts with no clients, so its sole client cannot conflict"
            )]
            guards
                .add_client(client)
                .expect("a single client cannot conflict");
        }
        return guards;
    }

    /// Dispatches one command against this handle's target, guarded by its identity.
    pub(crate) fn act(&self, cmd_name: &str, args: &[impl AsRef<str>]) -> Result<CommandResult> {
        let cmd = Command::with_args(cmd_name, args)?;
        return self.act_sequence(&CommandSequence::new(vec![cmd]));
    }

    pub(crate) fn read(&self, cmd_name: &str, args: &[impl AsRef<str>]) -> Result<CommandResult> {
        let cmd = Command::with_args(cmd_name, args)?;
        return self.read_sequence(&CommandSequence::new(vec![cmd]));
    }

    pub(crate) fn read_sequence(&self, seq: &CommandSequence) -> Result<CommandResult> {
        return self.act_sequence_with(seq, None, false, true);
    }

    pub(crate) fn act_values(
        &self,
        cmd_name: &str,
        args: &[String],
        values: Vec<CommandArg>,
        deadline: Option<Instant>,
        popup: bool,
    ) -> Result<CommandResult> {
        let mut cmd = Command::with_args(cmd_name, args)?;
        for value in values {
            cmd.arg_value(value)?;
        }

        return self.act_sequence_with(&CommandSequence::new(vec![cmd]), deadline, popup, false);
    }

    /// Dispatches several commands in one tmux invocation, guarded by this handle's identity.
    ///
    /// The identity check and the commands run in one command queue step, so neither a
    /// replacement daemon nor another client can interleave between them.
    pub(crate) fn act_sequence(&self, seq: &CommandSequence) -> Result<CommandResult> {
        return self.act_sequence_with(seq, None, false, false);
    }

    pub(crate) fn act_until(
        &self,
        cmd_name: &str,
        args: &[impl AsRef<str>],
        deadline: Instant,
        popup: bool,
    ) -> Result<CommandResult> {
        let cmd = Command::with_args(cmd_name, args)?;
        return self.act_sequence_with(
            &CommandSequence::new(vec![cmd]),
            Some(deadline),
            popup,
            false,
        );
    }

    fn act_sequence_with(
        &self,
        seq: &CommandSequence,
        deadline: Option<Instant>,
        popup: bool,
        read_only: bool,
    ) -> Result<CommandResult> {
        let budget = match deadline {
            Some(deadline) => OperationBudget::until(self.server.limits(), deadline)?,
            None => OperationBudget::new(self.server.limits())?,
        };
        return self.act_sequence_budget_with(seq, &budget, popup, read_only);
    }

    pub(crate) fn act_sequence_budget(
        &self,
        seq: &CommandSequence,
        budget: &OperationBudget,
    ) -> Result<CommandResult> {
        return self.act_sequence_budget_with(seq, budget, false, false);
    }

    fn act_sequence_budget_with(
        &self,
        seq: &CommandSequence,
        budget: &OperationBudget,
        popup: bool,
        read_only: bool,
    ) -> Result<CommandResult> {
        let name = match seq.commands() {
            [only] => only.name().to_string(),
            _ => "sequence".to_string(),
        };

        if self
            .server
            .bound_identity()
            .is_some_and(|bound| return bound != &self.origin)
        {
            return Err(Error::ServerChanged.into_operation(&name, Outcome::new(Effect::NotSent)));
        }

        let guarded = guard::wrap(seq, &self.guards())?;
        let opts = RunOptions {
            start: StartPolicy::ExistingOnly,
            input: None,
        };
        if self.server.transport() == Transport::Control
            && seq.commands().iter().any(|cmd| {
                return matches!(
                    cmd.name(),
                    "display-popup" | "display-menu" | "command-prompt"
                );
            })
        {
            return Err(Error::TransportUnsupported("interactive UI".to_string())
                .into_operation(&name, Outcome::new(Effect::NotSent)));
        }

        let execution = self.server.run_dispatched(
            &CommandSequence::new(vec![guarded]),
            opts,
            budget,
            if read_only {
                ReplyMode::Records
            } else {
                ReplyMode::Mutation
            },
        );
        let mut res = match execution {
            Ok(res) => res,
            Err(err) => {
                let outcome = err
                    .outcome()
                    .cloned()
                    .unwrap_or_else(|| match err.root_cause() {
                        Error::InvalidArgument(_) | Error::InputLimit | Error::NoServer => {
                            return Outcome::new(Effect::NotSent);
                        }
                        _ => return Outcome::new(Effect::Unknown),
                    });
                return Err(err.into_operation(&name, outcome));
            }
        };

        let scope = if self.link.is_some() {
            guard::GuardScope::Link
        } else if self.client.is_some() {
            guard::GuardScope::Client
        } else {
            guard::GuardScope::Server
        };
        if let Err(err) = guard::unwrap(&mut res, scope) {
            return Err(err.into_operation(&name, Outcome::new(Effect::NotSent)));
        }

        if popup && res.exit_code == Some(129) && res.stderr.is_empty() {
            return Ok(res);
        }

        if let Err(err) = res.check_success(&name) {
            let effect = match err.root_cause() {
                Error::NotFound(_) | Error::AlreadyExists(_) | Error::AmbiguousTarget(_) => {
                    Effect::Rejected
                }
                _ => Effect::Unknown,
            };
            return Err(err.into_operation(&name, Outcome::new(effect)));
        }

        return Ok(res);
    }

    /// Evaluates multiple explicit tmux format expressions in the target's context, guarded by identity.
    pub(crate) fn format_multi(
        &self,
        target: &str,
        kind: ObjectKind,
        exprs: &[&str],
    ) -> Result<Vec<Vec<u8>>> {
        if exprs.is_empty() {
            return Ok(Vec::new());
        }
        for expr in exprs {
            if !valid_string(expr) {
                return Err(Error::InvalidArgument(
                    "format expression contains NUL".to_string(),
                ));
            }
        }

        let fmt = expressions_format(exprs);
        let is_client = kind == ObjectKind::Client;
        let cmd = if is_client {
            let filter = format!("#{{==:#{{client_name}},{}}}", format_bytes(target));
            Command::with_args("list-clients", &["-f", &filter, "-F", &fmt])?
        } else {
            Command::with_args("display-message", &["-p", "-t", target, &fmt])?
        };

        let res = self.act_sequence_with(&CommandSequence::new(vec![cmd]), None, false, true)?;
        let rows = parse_records(&res.stdout, exprs.len())?;

        if is_client && rows.is_empty() {
            return Err(Error::NotFound(target.to_string()));
        }
        if rows.len() != 1 {
            return Err(Error::Protocol("expected single format record".to_string()));
        }

        let row = rows
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Protocol("missing format record row".to_string()))?;

        return Ok(row.into_iter().map(|s| return s.into_bytes()).collect());
    }

    /// Evaluates a single format expression in the target's context, guarded by identity.
    pub(crate) fn format(&self, target: &str, kind: ObjectKind, expr: &str) -> Result<Vec<u8>> {
        let rows = self.format_multi(target, kind, &[expr])?;
        return rows
            .into_iter()
            .next()
            .ok_or_else(|| return Error::Protocol("missing format record field".to_string()));
    }
}
