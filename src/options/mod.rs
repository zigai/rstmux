//! Scoped tmux configuration options.

mod accessors;

pub use accessors::*;

pub(crate) fn native_option_scope(name: &str) -> Option<Scope> {
    return accessors::native_scope(name);
}

use crate::command::{Command, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Effect, Error, Outcome, Result, StepOutcome};
use crate::executor::OperationBudget;
use crate::guard::{self, GuardScope, GuardSet};
use crate::server::Server;
use crate::wire::{parse_byte_words, parse_words};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

/// Native or selected scope of a configuration option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Server-wide options.
    Server,
    /// Global session defaults.
    GlobalSession,
    /// Session-local options.
    Session,
    /// Global window defaults.
    GlobalWindow,
    /// Window-local options.
    Window,
    /// Pane-local options.
    Pane,
}

/// A local setting and the effective setting after inheritance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionValue<T> {
    /// Value explicitly set in the selected scope.
    pub local: Option<T>,
    /// Effective value after inheritance.
    pub effective: Option<T>,
    /// Native origin when known.
    pub origin: Option<Scope>,
}

impl<T> OptionValue<T> {
    /// Converts each present value, retaining absence and provenance.
    ///
    /// # Errors
    /// Returns the first conversion error.
    pub fn try_map<U>(self, mut convert: impl FnMut(T) -> Result<U>) -> Result<OptionValue<U>> {
        return Ok(OptionValue {
            local: self.local.map(&mut convert).transpose()?,
            effective: self.effective.map(convert).transpose()?,
            origin: self.origin,
        });
    }
}

/// A populated array slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayEntry {
    /// Zero-based array index.
    pub index: usize,
    /// Value at this index.
    pub value: String,
}

/// One array mutation, performed in input order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayUpdate {
    /// Zero-based array index.
    pub index: usize,
    /// New value, or `None` to unset the index.
    pub value: Option<String>,
}

/// Positions in the update input confirmed applied.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArrayUpdateResult {
    /// Indices into the update input confirmed applied.
    pub applied: Vec<usize>,
}

/// Native `set-option` flags.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetOptionOptions {
    /// Value to assign, or `None` for native toggle behavior.
    pub value: Option<OsString>,
    /// Append to the existing value.
    pub append: bool,
    /// Expand tmux formats in the value.
    pub expand_format: bool,
    /// Set only when not already set.
    pub only_if_unset: bool,
}

/// Native `unset-option` behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnsetOptionOptions {
    /// Unset the window option and corresponding pane overrides (`-U`).
    pub cascade: bool,
}

/// An option returned by a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionEntry {
    /// Option name.
    pub name: String,
    /// Value if present.
    pub value: Option<String>,
    /// Whether inherited from another scope.
    pub inherited: bool,
}

/// Flags for listing options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListOptionOptions {
    /// Include inherited values.
    pub inherited: bool,
    /// Include hooks.
    pub hooks: bool,
}

const MAX_INDEX: usize = 1 << 30;

pub(crate) fn validate_name(name: &str) -> Result<(&str, Option<usize>)> {
    let (base, index) = match name.split_once('[') {
        Some((base, suffix)) => {
            let digits = suffix
                .strip_suffix(']')
                .ok_or_else(|| return Error::InvalidArgument("invalid option index".to_string()))?;
            if digits.is_empty()
                || !digits.bytes().all(|byte| return byte.is_ascii_digit())
                || (digits.len() > 1 && digits.starts_with('0'))
            {
                return Err(Error::InvalidArgument("invalid option index".to_string()));
            }
            let index = digits.bytes().try_fold(0usize, |value, byte| {
                return value
                    .checked_mul(10)
                    .and_then(|value| return value.checked_add(usize::from(byte - b'0')))
                    .ok_or_else(|| {
                        return Error::InvalidArgument("invalid option index".to_string());
                    });
            })?;
            if index > MAX_INDEX {
                return Err(Error::InvalidArgument(
                    "option index exceeds limit".to_string(),
                ));
            }
            (base, Some(index))
        }
        None => (name, None),
    };
    if base.is_empty()
        || base == "@"
        || !base
            .bytes()
            .all(|byte| return byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'@'))
    {
        return Err(Error::InvalidArgument("invalid option name".to_string()));
    }
    return Ok((base, index));
}

pub(crate) fn validate_user(name: &str) -> Result<()> {
    validate_name(name)?;

    if !name.starts_with('@') {
        return Err(Error::InvalidArgument(
            "user option requires an explicit @ prefix".to_string(),
        ));
    }
    return Ok(());
}

pub(crate) fn known_array(name: &str) -> bool {
    return matches!(
        name,
        "command-alias"
            | "codepoint-widths"
            | "terminal-features"
            | "terminal-overrides"
            | "user-keys"
            | "status-format"
            | "update-environment"
    );
}

/// Decodes one scalar response without collapsing present-empty into absence.
pub(crate) fn parse_scalar(output: &str, name: &str) -> Result<Option<OsString>> {
    if output.is_empty() {
        return Ok(None);
    }
    let output = output.strip_suffix('\n').ok_or_else(|| {
        return Error::Protocol("unterminated scalar option response".to_string());
    })?;
    let mut words = parse_byte_words(output).map_err(|error| {
        return Error::protocol_source("malformed scalar option response", error);
    })?;
    if words.len() != 2
        || !words.first().is_some_and(|word| {
            return word.strip_suffix(b"*").unwrap_or(word) == name.as_bytes();
        })
    {
        return Err(Error::Protocol(format!(
            "malformed scalar option response for {name}"
        )));
    }
    return Ok(words.pop().map(OsString::from_vec));
}

#[derive(Debug, Clone)]
pub(crate) struct OptionTarget {
    pub(crate) server: Server,
    pub(crate) scope: Scope,
    pub(crate) target_id: Option<String>,
}

impl OptionTarget {
    pub(crate) fn scope_args(&self) -> Vec<String> {
        let mut args = Vec::new();

        match self.scope {
            Scope::Server => args.push("-s".to_string()),
            Scope::GlobalSession => args.push("-g".to_string()),
            Scope::GlobalWindow => {
                args.push("-g".to_string());
                args.push("-w".to_string());
            }
            Scope::Window => args.push("-w".to_string()),
            Scope::Pane => args.push("-p".to_string()),
            Scope::Session => {}
        }
        if let Some(target) = &self.target_id {
            args.push("-t".to_string());
            args.push(target.clone());
        }
        return args;
    }

    fn require_reads(&self) -> Result<()> {
        if !self.server.support().scalar_reads {
            return Err(Error::TransportUnsupported("option reads".to_string()));
        }
        return Ok(());
    }

    fn get(&self, name: &str) -> Result<OptionValue<OsString>> {
        self.require_reads()?;
        // A separate fixed line is unambiguous: every nonempty scalar reply begins
        // with its validated name, and embedded newlines are quoted by tmux.
        const BOUNDARY: &str = "TRST-OPTION-LOCAL-END";
        let sequence = CommandSequence::new(vec![
            self.scalar_command(name, false)?,
            Command::with_args("display-message", &["-p", BOUNDARY])?,
            self.scalar_command(name, true)?,
        ]);
        let guarded = match self.server.bound_identity() {
            Some(identity) => guard::wrap(&sequence, &GuardSet::new(identity))?,
            None => guard::wrap_version(&sequence)?,
        };
        let budget = OperationBudget::new(self.server.limits())?;
        let mut result = self.server.run_with_budget(&guarded, existing(), &budget)?;
        guard::unwrap(&mut result, GuardScope::Server)?;
        result.check_success("show-options")?;
        let output = result.stdout_string()?;
        let boundary = format!("{BOUNDARY}\n");
        let (local, effective) = output
            .split_once(&boundary)
            .ok_or_else(|| return Error::Protocol("missing scalar option boundary".to_string()))?;

        return self.scalar_value(name, local, effective);
    }

    pub(crate) fn set_command(&self, name: &str, opts: SetOptionOptions) -> Result<Command> {
        validate_name(name)?;

        let mut args = self.scope_args();

        if opts.append {
            args.push("-a".to_string());
        }
        if opts.expand_format {
            args.push("-F".to_string());
        }
        if opts.only_if_unset {
            args.push("-o".to_string());
        }
        args.push("--".to_string());
        args.push(name.to_string());

        let mut command = Command::with_args("set-option", &args)?;

        if let Some(value) = opts.value {
            if value.as_bytes().contains(&0) {
                return Err(Error::InvalidArgument("value contains NUL".to_string()));
            }
            command.arg_os(value)?;
        }
        return Ok(command);
    }

    fn set(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
        self.server
            .run_checked(&self.set_command(name, opts)?, existing())?;
        return Ok(());
    }

    pub(crate) fn unset_command(&self, name: &str, opts: UnsetOptionOptions) -> Result<Command> {
        validate_name(name)?;

        let mut args = self.scope_args();
        args.push(if opts.cascade { "-U" } else { "-u" }.to_string());
        args.push("--".to_string());
        args.push(name.to_string());
        return Command::with_args("set-option", &args);
    }

    fn unset(&self, name: &str, opts: UnsetOptionOptions) -> Result<()> {
        self.server
            .run_checked(&self.unset_command(name, opts)?, existing())?;
        return Ok(());
    }

    fn array(&self, name: &str) -> Result<Vec<ArrayEntry>> {
        let (_, index) = validate_name(name)?;
        if index.is_some() {
            return Err(Error::InvalidArgument(
                "array name must not contain an index".to_string(),
            ));
        }
        self.require_reads()?;
        let mut args = self.scope_args();
        args.extend(["-A".to_string(), "--".to_string(), name.to_string()]);
        let result = self
            .server
            .run_checked(&Command::with_args("show-options", &args)?, existing())?;
        let output = result.stdout_string()?;

        let mut entries = Vec::new();

        for line in output.lines().filter(|line| return !line.is_empty()) {
            let (key, value) = line.split_once(' ').ok_or_else(|| {
                return Error::Protocol(format!("malformed array entry: {line:?}"));
            })?;
            let key = key.strip_suffix('*').unwrap_or(key);
            let (base, index) = validate_name(key).map_err(|error| {
                return Error::protocol_source(format!("malformed array index: {key:?}"), error);
            })?;
            if base != name {
                return Err(Error::Protocol("unexpected array option name".to_string()));
            }
            let index = index.ok_or_else(|| {
                return Error::InvalidArgument(format!("not an array option: {name}"));
            })?;
            let mut words = parse_words(value).map_err(|error| {
                return Error::protocol_source("malformed array value", error);
            })?;
            if words.len() != 1 {
                return Err(Error::Protocol(format!("malformed array value: {value:?}")));
            }
            entries.push(ArrayEntry {
                index,
                value: words.remove(0),
            });
        }

        return Ok(entries);
    }

    fn update_array(&self, name: &str, updates: &[ArrayUpdate]) -> Result<ArrayUpdateResult> {
        let (_, index) = validate_name(name)?;
        if index.is_some() {
            return Err(Error::InvalidArgument(
                "array name must not contain an index".to_string(),
            ));
        }
        let mut commands = Vec::with_capacity(updates.len());

        for update in updates {
            if update.index > MAX_INDEX {
                return Err(Error::InvalidArgument(
                    "option index exceeds limit".to_string(),
                ));
            }
            let indexed = format!("{name}[{}]", update.index);
            commands.push(match &update.value {
                Some(value) => self.set_command(
                    &indexed,
                    SetOptionOptions {
                        value: Some(OsString::from(value)),
                        ..Default::default()
                    },
                )?,
                None => self.unset_command(&indexed, UnsetOptionOptions::default())?,
            });
        }

        let budget = OperationBudget::new(self.server.limits())?;
        let identity = self
            .server
            .probe_budget(&budget)
            .map_err(|error| {
                let steps = (0..updates.len())
                    .map(|index| {
                        return StepOutcome {
                            index,
                            effect: Effect::NotSent,
                        };
                    })
                    .collect();
                return error.into_operation(
                    "update_array",
                    Outcome::new(Effect::NotSent).with_steps(steps),
                );
            })?
            .identity;
        let bound = self.server.with_bound_identity(identity);
        let mut applied = Vec::with_capacity(updates.len());

        for (index, command) in commands.iter().enumerate() {
            let execution = bound
                .run_typed_budget(command, existing(), &budget)
                .and_then(|result| {
                    result.check_success(command.name())?;
                    return Ok(result);
                });
            if let Err(error) = execution {
                let effect = error.outcome().map_or_else(
                    || match error.root_cause() {
                        Error::InputLimit | Error::NoServer | Error::ServerChanged => {
                            return Effect::NotSent;
                        }
                        _ if error
                            .command_result()
                            .is_some_and(|result| return result.exit_code.is_some()) =>
                        {
                            return Effect::Rejected;
                        }
                        _ => return Effect::Unknown,
                    },
                    |outcome| return outcome.effect,
                );
                let steps = (0..updates.len())
                    .map(|position| {
                        return StepOutcome {
                            index: position,
                            effect: if position < index {
                                Effect::Confirmed
                            } else if position == index {
                                effect
                            } else {
                                Effect::NotSent
                            },
                        };
                    })
                    .collect();
                let overall = if applied.is_empty() {
                    effect
                } else {
                    Effect::Confirmed
                };
                return Err(
                    error.into_operation("update_array", Outcome::new(overall).with_steps(steps))
                );
            }

            applied.push(index);
        }

        return Ok(ArrayUpdateResult { applied });
    }

    fn list(&self, opts: ListOptionOptions) -> Result<Vec<OptionEntry>> {
        self.require_reads()?;
        let result = self
            .server
            .run_checked(&self.list_command(opts)?, existing())?;
        return Ok(parse_option_list(&result.stdout_string()?));
    }

    pub(crate) fn list_command(&self, opts: ListOptionOptions) -> Result<Command> {
        let mut args = self.scope_args();

        if opts.inherited {
            args.push("-A".to_string());
        }
        if opts.hooks {
            args.push("-H".to_string());
        }
        return Command::with_args("show-options", &args);
    }

    pub(crate) fn scalar_command(&self, name: &str, inherited: bool) -> Result<Command> {
        let (base, index) = validate_name(name)?;
        if index.is_none() && known_array(base) {
            return Err(Error::InvalidArgument(
                "scalar API does not accept array options".to_string(),
            ));
        }
        let mut args = self.scope_args();
        args.push("-q".to_string());

        if inherited {
            args.push("-A".to_string());
        }
        args.extend(["--".to_string(), name.to_string()]);
        return Command::with_args("show-options", &args);
    }

    pub(crate) fn scalar_value(
        &self,
        name: &str,
        local: &str,
        effective: &str,
    ) -> Result<OptionValue<OsString>> {
        let (base, _) = validate_name(name)?;
        let local = parse_scalar(local, name)?;
        let effective = parse_scalar(effective, name)?;
        if local.is_some() && local != effective {
            return Err(Error::Inconsistent(format!(
                "local and effective values differ for {name}"
            )));
        }
        let origin = local.as_ref().and_then(|_| {
            if name.starts_with('@') {
                return Some(self.scope);
            }
            return accessors::native_scope(base).map(|native| match (native, self.scope) {
                (Scope::Session, Scope::GlobalSession) => return Scope::GlobalSession,
                (Scope::Window | Scope::Pane, Scope::GlobalWindow) => return Scope::GlobalWindow,
                (Scope::Pane, scope) if scope != Scope::Pane => return Scope::Window,
                _ => return native,
            });
        });

        return Ok(OptionValue {
            local,
            effective,
            origin,
        });
    }
}

pub(crate) fn parse_option_list(output: &str) -> Vec<OptionEntry> {
    let mut entries = Vec::new();
    for line in output.lines().filter(|line| return !line.is_empty()) {
        let (raw_name, value) = match line.split_once(' ') {
            Some((name, value)) => {
                let decoded = match parse_words(value) {
                    Ok(mut words) if words.len() == 1 => words.remove(0),
                    _ => value.to_string(),
                };
                (name, Some(decoded))
            }
            None => (line, None),
        };
        let (name, inherited) = raw_name
            .strip_suffix('*')
            .map_or((raw_name, false), |name| return (name, true));
        entries.push(OptionEntry {
            name: name.to_string(),
            value,
            inherited,
        });
    }

    return entries;
}

fn option_text(value: OsString) -> Result<String> {
    return String::from_utf8(value.into_vec()).map_err(Error::RecordEncoding);
}

fn existing() -> RunOptions {
    return RunOptions {
        start: StartPolicy::ExistingOnly,
        input: None,
    };
}

macro_rules! generic_options {
    ($receiver:ident) => {
        impl $receiver {
            /// Reads a scalar option's local and effective values as native bytes.
            /// # Errors
            /// Rejects invalid names, arrays, malformed replies, and failed queries.
            pub fn get(&self, name: &str) -> Result<OptionValue<OsString>> {
                return self.target.get(name);
            }
            fn text(&self, name: &str) -> Result<OptionValue<String>> {
                return self.get(name)?.try_map(option_text);
            }
            /// Sets a scalar or indexed option to native bytes.
            /// # Errors
            /// Rejects invalid names or values and native mutation failures.
            pub fn set(&self, name: &str, value: impl AsRef<OsStr>) -> Result<()> {
                return self.set_with(
                    name,
                    SetOptionOptions {
                        value: Some(value.as_ref().to_owned()),
                        ..Default::default()
                    },
                );
            }
            /// Sets an option with native flags.
            /// # Errors
            /// Rejects invalid names or values and native mutation failures.
            pub fn set_with(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
                return self.target.set(name, opts);
            }
            /// Unsets a local option.
            /// # Errors
            /// Rejects invalid names and native mutation failures.
            pub fn unset(&self, name: &str) -> Result<()> {
                return self.unset_with(name, UnsetOptionOptions::default());
            }
            /// Unsets an option, optionally cascading to panes.
            /// # Errors
            /// Rejects invalid names and native mutation failures.
            pub fn unset_with(&self, name: &str, opts: UnsetOptionOptions) -> Result<()> {
                return self.target.unset(name, opts);
            }
            /// Reads an explicitly prefixed user option.
            /// # Errors
            /// Requires an explicit valid `@` name and a valid scalar response.
            pub fn user(&self, name: &str) -> Result<OptionValue<OsString>> {
                validate_user(name)?;
                return self.get(name);
            }
            /// Sets an explicitly prefixed user option.
            /// # Errors
            /// Requires a valid `@` name and NUL-free value.
            pub fn set_user(&self, name: &str, value: impl AsRef<OsStr>) -> Result<()> {
                validate_user(name)?;
                return self.set(name, value);
            }
            /// Sets an explicitly prefixed user option with native flags.
            /// # Errors
            /// Requires a valid `@` name and NUL-free value.
            pub fn set_user_with(&self, name: &str, opts: SetOptionOptions) -> Result<()> {
                validate_user(name)?;
                return self.set_with(name, opts);
            }
            /// Unsets an explicitly prefixed user option.
            /// # Errors
            /// Requires a valid `@` name.
            pub fn unset_user(&self, name: &str) -> Result<()> {
                validate_user(name)?;
                return self.unset(name);
            }
            /// Unsets an explicitly prefixed user option with native flags.
            /// # Errors
            /// Requires a valid `@` name.
            pub fn unset_user_with(&self, name: &str, opts: UnsetOptionOptions) -> Result<()> {
                validate_user(name)?;
                return self.unset_with(name, opts);
            }
            /// Lists local options.
            /// # Errors
            /// Returns native query or decoding failures.
            pub fn list(&self) -> Result<Vec<OptionEntry>> {
                return self.list_with(ListOptionOptions::default());
            }
            /// Lists options with native flags.
            /// # Errors
            /// Returns native query or decoding failures.
            pub fn list_with(&self, opts: ListOptionOptions) -> Result<Vec<OptionEntry>> {
                return self.target.list(opts);
            }
            /// Reads sparse array entries, including inheritance.
            /// # Errors
            /// Rejects invalid names and malformed array replies.
            pub fn array(&self, name: &str) -> Result<Vec<ArrayEntry>> {
                return self.target.array(name);
            }
            /// Applies validated updates in order on one daemon and budget.
            /// # Errors
            /// Returns validation errors before mutation, or per-step execution outcomes.
            pub fn update_array(
                &self,
                name: &str,
                updates: &[ArrayUpdate],
            ) -> Result<ArrayUpdateResult> {
                return self.target.update_array(name, updates);
            }
        }
    };
}

/// Server-wide option accessor.
#[derive(Debug, Clone)]
pub struct ServerOptions {
    target: OptionTarget,
}

impl ServerOptions {
    pub(crate) fn new(server: Server) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Server,
                target_id: None,
            },
        };
    }
}

generic_options!(ServerOptions);

/// Session option accessor.
#[derive(Debug, Clone)]
pub struct SessionOptions {
    target: OptionTarget,
}

impl SessionOptions {
    pub(crate) fn global(server: Server) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::GlobalSession,
                target_id: None,
            },
        };
    }

    pub(crate) fn session(server: Server, session_id: String) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Session,
                target_id: Some(session_id),
            },
        };
    }
}

generic_options!(SessionOptions);

/// Window option accessor.
#[derive(Debug, Clone)]
pub struct WindowOptions {
    target: OptionTarget,
}

impl WindowOptions {
    pub(crate) fn global(server: Server) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::GlobalWindow,
                target_id: None,
            },
        };
    }

    pub(crate) fn window(server: Server, window_id: String) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Window,
                target_id: Some(window_id),
            },
        };
    }
}

generic_options!(WindowOptions);

/// Pane option accessor.
#[derive(Debug, Clone)]
pub struct PaneOptions {
    target: OptionTarget,
}

impl PaneOptions {
    pub(crate) fn new(server: Server, pane_id: String) -> Self {
        return Self {
            target: OptionTarget {
                server,
                scope: Scope::Pane,
                target_id: Some(pane_id),
            },
        };
    }
}

generic_options!(PaneOptions);

impl Server {
    /// Accesses server options.
    #[must_use]
    pub fn options(&self) -> ServerOptions {
        return ServerOptions::new(self.clone());
    }

    /// Accesses global session defaults.
    #[must_use]
    pub fn global_session_options(&self) -> SessionOptions {
        return SessionOptions::global(self.clone());
    }

    /// Accesses global window defaults.
    #[must_use]
    pub fn global_window_options(&self) -> WindowOptions {
        return WindowOptions::global(self.clone());
    }
}
