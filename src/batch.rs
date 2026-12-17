//! Ordered, preflight-guarded typed mutations.

use std::ffi::OsStr;

use crate::buffers::{BufferRef, PasteOptions};
use crate::command::{Command, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::create::{RespawnOptions, Size, build_program_args};
use crate::environment::EnvironmentScope;
use crate::error::{Effect, Error, Outcome, Result, StepOutcome};
use crate::executor::OperationBudget;
use crate::guard::{self, GuardScope, GuardSet};
use crate::handles::{Client, Pane, Session, Window};
use crate::hooks::HookScope;
use crate::input::{Key, SendKeysOptions};
use crate::layout::Layout;
use crate::options::{OptionTarget, Scope, SetOptionOptions, UnsetOptionOptions, validate_user};
use crate::read::{EnvironmentReadTarget, OptionReadTarget};
use crate::records::{ClientInfo, PaneInfo};
use crate::server::{ReplyMode, Server, ServerIdentity, Transport};
use crate::wire::{
    fits_client_command, literal_format, valid_session_name, valid_string, valid_window_name,
};

/// Client switching flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SwitchOptions {
    /// Toggle the client's read-only flag.
    pub toggle_read_only: bool,
    /// Preserve the client environment.
    pub preserve_environment: bool,
}

/// Window selection flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectWindowOptions {
    /// Preserve the zoom state.
    pub preserve_zoom: bool,
    /// Select the last window.
    pub last: bool,
}

/// Pane selection flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectPaneOptions {
    /// Preserve the zoom state.
    pub preserve_zoom: bool,
    /// Select the last pane.
    pub last: bool,
}

/// A non-replayable sequence of typed mutations.
#[derive(Debug)]
pub struct Batch {
    server: Server,
    guards: GuardSet,
    commands: Vec<Command>,
    input: Option<(usize, Vec<u8>)>,
}

impl Server {
    /// Creates an empty mutation batch. Nothing is sent until `run`.
    pub fn batch(&self) -> Batch {
        return Batch {
            server: self.clone(),
            guards: self
                .bound_identity()
                .map_or_else(GuardSet::default, GuardSet::new),
            commands: Vec::new(),
            input: None,
        };
    }
}

impl Batch {
    fn add(mut self, command: Command) -> Self {
        self.commands.push(command);
        return self;
    }

    fn pane(&mut self, pane: &Pane) -> Result<()> {
        return self
            .guards
            .merge(&pane.batch_guards(&self.server).map_err(not_sent)?)
            .map_err(not_sent);
    }

    fn window(&mut self, window: &Window) -> Result<()> {
        return self
            .guards
            .merge(&window.batch_guards(&self.server).map_err(not_sent)?)
            .map_err(not_sent);
    }

    fn session(&mut self, session: &Session) -> Result<()> {
        return self
            .guards
            .merge(&session.batch_guards(&self.server).map_err(not_sent)?)
            .map_err(not_sent);
    }

    fn client(&mut self, client: &Client) -> Result<()> {
        return self
            .guards
            .merge(&client.batch_guards(&self.server).map_err(not_sent)?)
            .map_err(not_sent);
    }

    /// Requires the observed daemon incarnation.
    ///
    /// # Errors
    ///
    /// Returns an error if the identity conflicts with an existing guard.
    pub fn guard_server(mut self, identity: &ServerIdentity) -> Result<Self> {
        self.guards.add_identity(identity).map_err(not_sent)?;
        return Ok(self);
    }

    /// Requires the observed pane incarnation and its session/window context.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane belongs to another daemon or conflicts with a guard.
    pub fn guard_pane(mut self, info: &PaneInfo) -> Result<Self> {
        info.handle(self.server.clone()).map_err(not_sent)?;
        self.guards.add_pane(info).map_err(not_sent)?;
        return Ok(self);
    }

    /// Requires the observed client to remain writable.
    ///
    /// # Errors
    ///
    /// Returns an error if the client belongs to another daemon or conflicts with a guard.
    pub fn guard_client_writable(mut self, info: &ClientInfo) -> Result<Self> {
        info.handle(self.server.clone()).map_err(not_sent)?;
        self.guards.add_client_writable(info).map_err(not_sent)?;
        return Ok(self);
    }

    /// Close a client's popup.
    ///
    /// # Errors
    ///
    /// Returns an error if the client is from another daemon or its guards conflict.
    pub fn close_popup(mut self, c: &Client) -> Result<Self> {
        self.client(c)?;
        return Ok(self.add(Command::with_args(
            "display-popup",
            &["-C", "-c", c.name().as_str()],
        )?));
    }

    /// Switch a client to a session.
    ///
    /// # Errors
    ///
    /// Returns an error if either handle is from another daemon or its guards conflict.
    pub fn switch_client(mut self, c: &Client, s: &Session, opts: SwitchOptions) -> Result<Self> {
        self.client(c)?;
        self.session(s)?;
        let mut a = vec!["-c", c.name().as_str(), "-t", s.id().as_str()];
        if opts.toggle_read_only {
            a.push("-r");
        }
        if opts.preserve_environment {
            a.push("-E");
        }
        return Ok(self.add(Command::with_args("switch-client", &a)?));
    }

    /// Change a client's key table.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid table or a foreign or conflicting client.
    pub fn switch_client_key_table(mut self, c: &Client, table: &str) -> Result<Self> {
        self.client(c)?;
        if table.is_empty()
            || !table
                .bytes()
                .all(|b| return b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'@'))
        {
            return Err(Error::InvalidArgument("invalid key table".into()));
        }
        return Ok(self.add(Command::with_args(
            "switch-client",
            &["-c", c.name().as_str(), "-T", table],
        )?));
    }

    /// Send a key to a client.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid key or a foreign or conflicting client.
    pub fn send_client_key(mut self, c: &Client, key: &Key) -> Result<Self> {
        self.client(c)?;

        if !key.is_valid() {
            return Err(Error::InvalidArgument("invalid key".into()));
        }
        return Ok(self.add(Command::with_args(
            "send-keys",
            &["-K", "-c", c.name().as_str(), "--", key.as_ref()],
        )?));
    }

    /// Select a window.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is from another daemon or its guards conflict.
    pub fn select_window(mut self, w: &Window, opts: SelectWindowOptions) -> Result<Self> {
        self.window(w)?;
        let mut a = vec!["-t", w.id().as_str()];
        if opts.preserve_zoom {
            a.push("-Z");
        }
        if opts.last {
            a.push("-l");
        }
        return Ok(self.add(Command::with_args("select-window", &a)?));
    }

    /// Select a pane.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is from another daemon or its guards conflict.
    pub fn select_pane(mut self, p: &Pane, opts: SelectPaneOptions) -> Result<Self> {
        self.pane(p)?;
        let mut a = vec!["-t", p.id().as_str()];
        if opts.preserve_zoom {
            a.push("-Z");
        }
        if opts.last {
            a.push("-l");
        }
        return Ok(self.add(Command::with_args("select-pane", &a)?));
    }

    /// Set a pane's literal title.
    ///
    /// # Errors
    ///
    /// Returns an error for a NUL-containing title or a foreign or conflicting pane.
    pub fn set_pane_title(mut self, p: &Pane, title: &str) -> Result<Self> {
        self.pane(p)?;

        if !valid_string(title) {
            return Err(Error::InvalidArgument("title contains NUL".into()));
        }
        return Ok(self.add(Command::with_args(
            "select-pane",
            &["-t", p.id().as_str(), "-T", &literal_format(title)],
        )?));
    }

    /// Rename a window.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or a foreign or conflicting window.
    pub fn rename_window(mut self, w: &Window, name: &str) -> Result<Self> {
        self.window(w)?;
        return Ok(self.add(Command::with_args(
            "rename-window",
            &rename_args(w.id().as_str(), name, true)?,
        )?));
    }

    /// Rename a session.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or a foreign or conflicting session.
    pub fn rename_session(mut self, s: &Session, name: &str) -> Result<Self> {
        self.session(s)?;
        return Ok(self.add(Command::with_args(
            "rename-session",
            &rename_args(s.id().as_str(), name, false)?,
        )?));
    }

    /// Destroy a pane.
    ///
    /// # Errors
    ///
    /// Returns an error if the pane is from another daemon or its guards conflict.
    pub fn kill_pane(mut self, p: &Pane) -> Result<Self> {
        self.pane(p)?;
        return Ok(self.add(Command::with_args("kill-pane", &["-t", p.id().as_str()])?));
    }

    /// Destroy a window.
    ///
    /// # Errors
    ///
    /// Returns an error if the window is from another daemon or its guards conflict.
    pub fn kill_window(mut self, w: &Window) -> Result<Self> {
        self.window(w)?;
        return Ok(self.add(Command::with_args("kill-window", &["-t", w.id().as_str()])?));
    }

    /// Destroy a session.
    ///
    /// # Errors
    ///
    /// Returns an error if the session is from another daemon or its guards conflict.
    pub fn kill_session(mut self, s: &Session) -> Result<Self> {
        self.session(s)?;
        return Ok(self.add(Command::with_args(
            "kill-session",
            &["-t", s.id().as_str()],
        )?));
    }

    /// Resize a window.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid dimensions or a foreign or conflicting window.
    pub fn resize_window(mut self, w: &Window, size: Size) -> Result<Self> {
        self.window(w)?;
        return Ok(self.add(resize("resize-window", w.id().as_str(), size)?));
    }

    /// Resize a pane.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid dimensions or a foreign or conflicting pane.
    pub fn resize_pane(mut self, p: &Pane, size: Size) -> Result<Self> {
        self.pane(p)?;
        return Ok(self.add(resize("resize-pane", p.id().as_str(), size)?));
    }

    /// Set a window layout.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid layout or a foreign or conflicting window.
    pub fn select_layout(mut self, w: &Window, layout: &Layout) -> Result<Self> {
        self.window(w)?;

        let value = layout.as_str();
        if value.is_empty() || !valid_string(value) {
            return Err(Error::InvalidArgument("invalid layout".into()));
        }
        return Ok(self.add(Command::with_args(
            "select-layout",
            &["-t", w.id().as_str(), value],
        )?));
    }

    /// Respawn a pane.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid respawn options or a foreign or conflicting pane.
    pub fn respawn_pane(mut self, p: &Pane, mut opts: RespawnOptions) -> Result<Self> {
        self.pane(p)?;
        opts.dir = self.server.resolve_optional_path(opts.dir.as_deref());
        return Ok(self.add(respawn_command(p.id().as_str(), &opts)?));
    }

    /// Send keys to a pane.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid keys or options, or a foreign or conflicting pane.
    pub fn send_keys(mut self, p: &Pane, opts: SendKeysOptions, keys: &[Key]) -> Result<Self> {
        self.pane(p)?;
        return Ok(self.add(send_keys_command(p.id().as_str(), &opts, keys)?));
    }

    /// Send text to a pane.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid text or options, or a foreign or conflicting pane.
    pub fn send_text(mut self, p: &Pane, text: &str, opts: SendKeysOptions) -> Result<Self> {
        self.pane(p)?;
        return Ok(self.add(send_text_command(p.id().as_str(), text, &opts)?));
    }

    /// Load nonempty binary data into a buffer. Only one binary load is permitted.
    ///
    /// # Errors
    ///
    /// Returns an error for control transport, empty or repeated input, or an input limit.
    pub fn write_buffer(mut self, b: &BufferRef, data: &[u8]) -> Result<Self> {
        if self.server.transport() == Transport::Control {
            return Err(Error::TransportUnsupported("binary buffer input".into()));
        }
        if data.is_empty() || self.input.is_some() {
            return Err(Error::InvalidArgument(
                "batch requires one nonempty binary write".into(),
            ));
        }
        if data.len() > self.server.limits().input_bytes {
            return Err(Error::InputLimit);
        }
        let mut a = Vec::new();

        if let Some(name) = b.as_name() {
            a.extend(["-b", name]);
        }
        a.push("-");
        self.input = Some((self.commands.len(), data.to_vec()));
        return Ok(self.add(Command::with_args("load-buffer", &a)?));
    }

    /// Paste the selected buffer into a pane.
    ///
    /// # Errors
    ///
    /// Returns an error for conflicting or invalid paste options, or a foreign or conflicting pane.
    pub fn paste_buffer(mut self, p: &Pane, b: &BufferRef, mut opts: PasteOptions) -> Result<Self> {
        self.pane(p)?;
        if opts
            .buffer
            .as_deref()
            .is_some_and(|name| return Some(name) != b.as_name())
        {
            return Err(Error::InvalidArgument("conflicting paste buffer".into()));
        }
        opts.buffer = b.as_name().map(str::to_string);
        return Ok(self.add(paste_command(p.id().as_str(), &opts)?));
    }

    /// Delete a buffer.
    ///
    /// # Errors
    ///
    /// Returns an error if the buffer command cannot be constructed.
    pub fn delete_buffer(self, b: &BufferRef) -> Result<Self> {
        let mut a = Vec::new();

        if let Some(name) = b.as_name() {
            a.extend(["-b", name]);
        }
        return Ok(self.add(Command::with_args("delete-buffer", &a)?));
    }

    fn option_target(&mut self, target: OptionReadTarget) -> Result<OptionTarget> {
        let (scope, id) = match target {
            OptionReadTarget::Server => (Scope::Server, None),
            OptionReadTarget::GlobalSession => (Scope::GlobalSession, None),
            OptionReadTarget::GlobalWindow => (Scope::GlobalWindow, None),
            OptionReadTarget::Session(s) => {
                self.session(&s)?;
                (Scope::Session, Some(s.id().to_string()))
            }
            OptionReadTarget::Window(w) => {
                self.window(&w)?;
                (Scope::Window, Some(w.id().to_string()))
            }
            OptionReadTarget::Pane(p) => {
                self.pane(&p)?;
                (Scope::Pane, Some(p.id().to_string()))
            }
        };
        return Ok(OptionTarget {
            server: self.server.clone(),
            scope,
            target_id: id,
        });
    }

    /// Set an option with native flags.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid option settings or a foreign or conflicting target.
    pub fn set_option(
        mut self,
        target: OptionReadTarget,
        name: &str,
        opts: SetOptionOptions,
    ) -> Result<Self> {
        let cmd = self.option_target(target)?.set_command(name, opts)?;
        return Ok(self.add(cmd));
    }

    /// Unset an option.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid option name or a foreign or conflicting target.
    pub fn unset_option(
        mut self,
        target: OptionReadTarget,
        name: &str,
        opts: UnsetOptionOptions,
    ) -> Result<Self> {
        let cmd = self.option_target(target)?.unset_command(name, opts)?;
        return Ok(self.add(cmd));
    }

    /// Set a user option.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid user option or a foreign or conflicting target.
    pub fn set_user_option(
        self,
        target: OptionReadTarget,
        name: &str,
        value: impl AsRef<OsStr>,
    ) -> Result<Self> {
        validate_user(name)?;
        return self.set_option(
            target,
            name,
            SetOptionOptions {
                value: Some(value.as_ref().to_owned()),
                ..Default::default()
            },
        );
    }

    /// Unset a user option.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid user option name or a foreign or conflicting target.
    pub fn unset_user_option(self, target: OptionReadTarget, name: &str) -> Result<Self> {
        validate_user(name)?;
        return self.unset_option(target, name, UnsetOptionOptions::default());
    }

    fn environment_target(&mut self, target: EnvironmentReadTarget) -> Result<EnvironmentScope> {
        return Ok(match target {
            EnvironmentReadTarget::Global => EnvironmentScope::global(self.server.clone()),
            EnvironmentReadTarget::Session(s) => {
                self.session(&s)?;
                EnvironmentScope::session(self.server.clone(), s.id().clone())
            }
        });
    }

    /// Set an environment variable.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or value, or a foreign or conflicting session.
    pub fn set_environment(
        mut self,
        target: EnvironmentReadTarget,
        name: &str,
        value: &str,
    ) -> Result<Self> {
        let cmd = self
            .environment_target(target)?
            .change_command(name, Some(value), None)?;
        return Ok(self.add(cmd));
    }

    /// Set a hidden environment variable.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or value, or a foreign or conflicting session.
    pub fn set_hidden_environment(
        mut self,
        target: EnvironmentReadTarget,
        name: &str,
        value: &str,
    ) -> Result<Self> {
        let cmd = self
            .environment_target(target)?
            .change_command(name, Some(value), Some("-h"))?;
        return Ok(self.add(cmd));
    }

    /// Unset an environment variable.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or a foreign or conflicting session.
    pub fn unset_environment(mut self, target: EnvironmentReadTarget, name: &str) -> Result<Self> {
        let cmd = self
            .environment_target(target)?
            .change_command(name, None, Some("-u"))?;
        return Ok(self.add(cmd));
    }

    /// Mark an environment variable removed.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or a foreign or conflicting session.
    pub fn remove_environment(mut self, target: EnvironmentReadTarget, name: &str) -> Result<Self> {
        let cmd = self
            .environment_target(target)?
            .change_command(name, None, Some("-r"))?;
        return Ok(self.add(cmd));
    }

    /// Queue installing `command` on `hook` in `scope`, such as `after-new-window[3]`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid hook name, a scope mismatch, invalid command text, or
    /// a scope of another server.
    pub fn set_hook(
        self,
        scope: &HookScope,
        hook: &str,
        command: &CommandSequence,
    ) -> Result<Self> {
        self.require_server(scope.server())?;
        let cmd = scope.set_command(hook, command).map_err(not_sent)?;
        return Ok(self.add(cmd));
    }

    /// Queue removing `hook` in `scope`, such as `after-new-window[3]`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid hook name, a scope mismatch, or a scope of another
    /// server.
    pub fn unset_hook(self, scope: &HookScope, hook: &str) -> Result<Self> {
        self.require_server(scope.server())?;
        let cmd = scope.unset_command(hook).map_err(not_sent)?;
        return Ok(self.add(cmd));
    }

    fn require_server(&self, server: &Server) -> Result<()> {
        if server.endpoint() != self.server.endpoint() {
            return Err(not_sent(Error::InvalidArgument(
                "hook scope belongs to another server".to_string(),
            )));
        }
        return Ok(());
    }

    /// Execute in order, in as few tmux command lists as tmux's client command limits allow.
    ///
    /// Every command list carries the batch's guards; a batch that needs more than one is
    /// pinned to the daemon that answers first.
    ///
    /// # Errors
    ///
    /// Returns an error if guards fail, limits are exceeded, or dispatch fails. tmux stops a
    /// command list at its first failure, and command lists that already ran keep their
    /// effects; the error's [`Outcome::steps`] reports each queued command.
    pub fn run(mut self) -> Result<()> {
        if self.commands.is_empty() {
            return Ok(());
        }
        let budget = OperationBudget::new(self.server.limits())?;
        let split = self
            .input
            .as_ref()
            .map_or(self.commands.len(), |(i, _)| return i + 1);
        if split > self.commands.len() {
            return Err(Error::Protocol("invalid batch input position".to_string()));
        }

        let mut parts = self.parts(split)?;

        if (self.input.is_some() || parts.len() > 1) && !self.guards.has_identity() {
            let identity = self.server.probe_budget(&budget)?.identity;
            self.guards.add_identity(&identity)?;
            parts = self.parts(split)?;
        }

        // Preflight every command list and stdin together before dispatching any.
        let total = parts
            .iter()
            .flat_map(|part| return part.command.wire_args())
            .chain(self.server.base_args(StartPolicy::ExistingOnly))
            .fold(0usize, |size, arg| return size.saturating_add(arg.len()))
            .saturating_add(
                self.input
                    .as_ref()
                    .map_or(0, |(_, bytes)| return bytes.len()),
            );
        if total > budget.remaining_input() {
            return Err(Error::InputLimit.into_operation("batch", Outcome::new(Effect::NotSent)));
        }

        let mut input = self.input.take().map(|(_, bytes)| return bytes);
        let mut steps = (0..self.commands.len())
            .map(|index| {
                return StepOutcome {
                    index,
                    effect: Effect::NotSent,
                };
            })
            .collect::<Vec<_>>();

        for part in parts {
            let part_input = if part.input { input.take() } else { None };
            let range = part.start..part.start + part.len;
            if let Err(error) = execute(&self.server, part.command, part_input, &budget, part.scope)
            {
                let effect = error.outcome().map_or(Effect::Unknown, |o| return o.effect);
                for step in steps.get_mut(range).unwrap_or_default() {
                    step.effect = effect;
                }

                let aggregate = if part.start > 0 && effect == Effect::NotSent {
                    Effect::Unknown
                } else {
                    effect
                };
                return Err(batch_error(
                    error,
                    Outcome::new(aggregate).with_steps(steps),
                ));
            }

            for step in steps.get_mut(range).unwrap_or_default() {
                step.effect = Effect::Confirmed;
            }
        }
        return Ok(());
    }

    fn parts(&self, split: usize) -> Result<Vec<Part>> {
        let (prefix, suffix) = self.commands.split_at_checked(split).ok_or_else(|| {
            return Error::Protocol("invalid batch input position".to_string());
        })?;
        let mut parts = self.chunk(prefix, 0, &self.guards)?;

        if self.input.is_some()
            && let Some(last) = parts.last_mut()
        {
            last.input = true;
        }
        if !suffix.is_empty() {
            parts.extend(self.chunk(suffix, split, &self.guards.identity_only())?);
        }
        return Ok(parts);
    }

    fn chunk(&self, commands: &[Command], start: usize, guards: &GuardSet) -> Result<Vec<Part>> {
        let wrap = |commands: &[Command]| {
            return guard::wrap(&CommandSequence::new(commands.to_vec()), guards);
        };
        if self.server.transport() == Transport::Control {
            return Ok(vec![Part {
                start,
                len: commands.len(),
                command: wrap(commands)?,
                scope: guards.scope(),
                input: false,
            }]);
        }

        let mut parts = Vec::new();
        let mut from = 0;

        while from < commands.len() {
            let mut to = from.saturating_add(1);
            let mut command = wrap(commands.get(from..to).unwrap_or_default())?;
            if !fits_client_command(&command.wire_args()) {
                return Err(not_sent(Error::InputLimit));
            }
            while let Some(candidate) = commands.get(from..to.saturating_add(1)) {
                let wrapped = wrap(candidate)?;
                if !fits_client_command(&wrapped.wire_args()) {
                    break;
                }
                command = wrapped;
                to = to.saturating_add(1);
            }
            parts.push(Part {
                start: start.saturating_add(from),
                len: to.saturating_sub(from),
                command,
                scope: guards.scope(),
                input: false,
            });
            from = to;
        }
        return Ok(parts);
    }
}

struct Part {
    start: usize,
    len: usize,
    command: Command,
    scope: GuardScope,
    input: bool,
}

fn batch_error(error: Error, outcome: Outcome) -> Error {
    return match error {
        Error::Operation {
            operation, source, ..
        } if operation == "batch" => Error::Operation {
            operation,
            outcome,
            source,
        },
        other => other.into_operation("batch", outcome),
    };
}

fn not_sent(error: Error) -> Error {
    return error.into_operation("batch", Outcome::new(Effect::NotSent));
}

fn execute(
    server: &Server,
    cmd: Command,
    input: Option<Vec<u8>>,
    budget: &OperationBudget,
    scope: GuardScope,
) -> Result<()> {
    let mut result = server
        .run_dispatched(
            &CommandSequence::new(vec![cmd]),
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input,
            },
            budget,
            ReplyMode::Mutation,
        )
        .map_err(|e| {
            let effect = e.outcome().map_or(Effect::Unknown, |o| return o.effect);
            return e.into_operation("batch", Outcome::new(effect));
        })?;
    guard::unwrap(&mut result, scope).map_err(not_sent)?;
    result.check_success("batch")?;
    return Ok(());
}

fn resize(command: &str, id: &str, size: Size) -> Result<Command> {
    return Command::with_args(
        command,
        &resize_args(id, Some(size.width), Some(size.height))?,
    );
}

fn key_args(id: &str, opts: &SendKeysOptions, literal_flag: bool) -> Vec<String> {
    let mut a = vec!["-t".into(), id.into()];
    if opts.hex {
        a.push("-H".into());
    }
    if opts.expand_format {
        a.push("-F".into());
    }
    if opts.reset {
        a.push("-R".into());
    }
    if let Some(n) = opts.repeat {
        a.extend(["-N".into(), n.to_string()]);
    }
    if literal_flag && opts.literal {
        a.push("-l".into());
    }
    return a;
}

pub(crate) fn send_keys_command(id: &str, opts: &SendKeysOptions, keys: &[Key]) -> Result<Command> {
    let mut args = key_args(id, opts, true);

    if !keys.is_empty() {
        args.push("--".into());
        for key in keys {
            if !key.is_valid() {
                return Err(Error::InvalidArgument(format!("invalid key: {key:?}")));
            }
            args.push(key.to_string());
        }
    }

    return Command::with_args("send-keys", &args);
}

pub(crate) fn send_text_command(id: &str, text: &str, opts: &SendKeysOptions) -> Result<Command> {
    if !valid_string(text) {
        return Err(Error::InvalidArgument("text contains NUL".into()));
    }
    let mut args = key_args(id, opts, false);

    if !opts.hex && !opts.expand_format {
        args.push("-l".into());
    }
    args.extend(["--".into(), text.into()]);
    return Command::with_args("send-keys", &args);
}

pub(crate) fn paste_command(id: &str, opts: &PasteOptions) -> Result<Command> {
    let mut args = vec!["-t".to_string(), id.to_string()];
    if let Some(name) = &opts.buffer {
        BufferRef::name(name.clone())?;
        args.extend(["-b".into(), name.clone()]);
    }
    if opts.delete {
        args.push("-d".into());
    }
    if opts.bracketed_paste {
        args.push("-p".into());
    }
    if opts.replace_escapes {
        if opts.separator.is_some() {
            return Err(Error::InvalidArgument("conflicting paste separator".into()));
        }
        args.push("-r".into());
    }
    if let Some(separator) = &opts.separator {
        if !valid_string(separator) {
            return Err(Error::InvalidArgument("separator contains NUL".into()));
        }
        args.extend(["-s".into(), separator.clone()]);
    }
    return Command::with_args("paste-buffer", &args);
}

pub(crate) fn respawn_command(id: &str, opts: &RespawnOptions) -> Result<Command> {
    let mut args = vec!["-t".to_string(), id.to_string()];
    if opts.kill {
        args.push("-k".into());
    }

    let values = build_program_args(
        opts.dir.as_deref(),
        opts.env.as_ref(),
        opts.tmux_env.as_ref(),
        opts.program.as_ref(),
    )?;

    let mut command = Command::with_args("respawn-pane", &args)?;
    for value in values {
        command.arg_value(value)?;
    }
    return Ok(command);
}

pub(crate) fn rename_args(id: &str, name: &str, window: bool) -> Result<Vec<String>> {
    let valid = if window {
        !name.is_empty() && valid_window_name(name)
    } else {
        valid_session_name(name)
    };
    if !valid {
        return Err(Error::InvalidArgument(format!(
            "invalid {} name: {name:?}",
            if window { "window" } else { "session" }
        )));
    }
    return Ok(vec![
        "-t".into(),
        id.into(),
        "--".into(),
        literal_format(name),
    ]);
}

pub(crate) fn resize_args(
    id: &str,
    width: Option<usize>,
    height: Option<usize>,
) -> Result<Vec<String>> {
    if width == Some(0) || height == Some(0) {
        return Err(Error::InvalidArgument("size must be positive".into()));
    }
    let mut args = vec!["-t".into(), id.into()];
    if let Some(width) = width {
        args.extend(["-x".into(), width.to_string()]);
    }
    if let Some(height) = height {
        args.extend(["-y".into(), height.to_string()]);
    }
    return Ok(args);
}
