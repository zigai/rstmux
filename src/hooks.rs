//! Scoped tmux hooks and key bindings management.

use crate::command::{Command, CommandResult, CommandSequence, RunOptions};
use crate::config::StartPolicy;
use crate::error::{Error, Result};
use crate::executor::OperationBudget;
use crate::guard::{self, GuardScope, GuardSet};
use crate::handles::{PaneId, SessionId, WindowId};
use crate::input::Key;
use crate::options::{Scope, native_option_scope};
use crate::reports::decode_messages;
use crate::server::Server;
use crate::server::{ReplyMode, ServerInfo};
use crate::wire::valid_string;
use crate::wire::{next_word, parse_words, split_binding_sequence};
use std::collections::{HashMap, HashSet};

/// Options for registering or updating a key binding.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BindOptions {
    /// Ask tmux to repeat the binding while the repeat timer is active.
    pub repeat: bool,
    /// Set a displayed note; a nonempty note takes precedence over clearing it.
    pub note: Option<String>,
    /// Clear the displayed note when no nonempty note is supplied.
    pub clear_note: bool,
}

/// Options for removing key bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnbindOptions {
    /// Remove all bindings in the selected table.
    pub all: bool,
    /// Ignore a missing binding as supported by tmux.
    pub quiet: bool,
}

/// Native key binding query selection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BindingsOptions {
    /// Restrict the query to a key table.
    pub table: Option<String>,
    /// Restrict the query to this key, including native aliases.
    pub key: Option<Key>,
    /// Return at most the first matching binding or note.
    pub first_match: bool,
    /// Select only bindings with notes.
    pub notes_only: bool,
    /// Prefix used to interpret displayed note keys.
    pub prefix: Option<String>,
}

/// Exact command text, with typed commands only when no evaluation is required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPayload {
    raw: String,
    sequence: Option<CommandSequence>,
}

impl CommandPayload {
    /// Returns the exact command payload as reported by tmux.
    #[must_use]
    pub fn raw(&self) -> &str {
        return &self.raw;
    }

    /// Returns parsed commands when the payload needs no tmux evaluation.
    #[must_use]
    pub fn commands(&self) -> Option<&[Command]> {
        return self.sequence.as_ref().map(CommandSequence::commands);
    }
}

/// A binding observation retaining its exact list-keys source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingInfo {
    /// Native table containing the binding.
    pub table: String,
    /// Bound key.
    pub key: Key,
    /// Whether this binding repeats.
    pub repeat: bool,
    /// Exact payload and any non-evaluating parse of it.
    pub payload: CommandPayload,
    raw: String,
}

impl BindingInfo {
    /// Returns the exact source line reported by tmux.
    #[must_use]
    pub fn raw(&self) -> &str {
        return &self.raw;
    }

    /// Whether the payload could be parsed without evaluating tmux syntax.
    #[must_use]
    pub fn parsed(&self) -> bool {
        return self.payload.commands().is_some();
    }
}

/// A note as displayed by tmux, including its displayed key prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingNote {
    /// Exact source line reported by tmux.
    pub raw: String,
    /// Displayed key, including its prefix.
    pub key: String,
    /// Note text associated with the key.
    pub note: String,
}

/// A single hook entry returned by listing hooks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEntry {
    /// Hook event name (e.g. "client-attached", "pane-died").
    pub name: String,
    /// Command sequence bound to this hook.
    pub command: String,
}

/// Scope target for tmux hooks (`set-hook` / `show-hooks`).
#[derive(Debug, Clone)]
pub struct HookScope {
    server: Server,
    flag: Option<&'static str>,
    target_id: Option<String>,
}

impl HookScope {
    /// Global hook scope (`-g` flag).
    #[must_use]
    pub const fn global(server: Server) -> Self {
        return Self {
            server,
            flag: Some("-g"),
            target_id: None,
        };
    }

    /// Session-specific hook scope.
    #[must_use]
    pub fn session(server: Server, session_id: SessionId) -> Self {
        return Self {
            server,
            flag: None,
            target_id: Some(session_id.to_string()),
        };
    }

    /// Window-specific hook scope (`-w` flag).
    #[must_use]
    pub fn window(server: Server, window_id: WindowId) -> Self {
        return Self {
            server,
            flag: Some("-w"),
            target_id: Some(window_id.to_string()),
        };
    }

    /// Pane-specific hook scope (`-p` flag).
    #[must_use]
    pub fn pane(server: Server, pane_id: PaneId) -> Self {
        return Self {
            server,
            flag: Some("-p"),
            target_id: Some(pane_id.to_string()),
        };
    }

    fn validate_hook(&self, hook: &str) -> Result<()> {
        if !valid_string(hook) || hook.is_empty() {
            return Err(Error::InvalidArgument("invalid hook name".to_string()));
        }
        let base = hook.split_once('[').map_or(hook, |(base, _)| return base);
        let native = native_option_scope(base);
        let is_session = native == Some(Scope::Session)
            || base.starts_with("after-")
            || base.starts_with("session-")
            || base.starts_with("client-")
            || base.starts_with("alert-")
            || matches!(
                base,
                "window-linked" | "window-unlinked" | "command-error" | "marked-pane-changed"
            );
        let is_window = native == Some(Scope::Window)
            || (base.starts_with("window-")
                && !matches!(base, "window-linked" | "window-unlinked"));
        let is_server = native == Some(Scope::Server);

        match self.flag {
            Some("-w") if is_session || is_server => {
                return Err(Error::InvalidArgument(format!(
                    "hook {hook:?} is not window-scoped"
                )));
            }
            Some("-p") if is_session || is_window || is_server => {
                return Err(Error::InvalidArgument(format!(
                    "hook {hook:?} is not pane-scoped"
                )));
            }
            _ => return Ok(()),
        }
    }

    pub(crate) fn server(&self) -> &Server {
        return &self.server;
    }

    pub(crate) fn set_command(&self, hook: &str, command: &CommandSequence) -> Result<Command> {
        self.validate_hook(hook)?;

        let mut args = Vec::new();

        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());
        args.push(command.to_command_text()?);
        return Command::with_args("set-hook", &args);
    }

    pub(crate) fn unset_command(&self, hook: &str) -> Result<Command> {
        self.validate_hook(hook)?;

        let mut args = vec!["-u".to_string()];
        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());
        return Command::with_args("set-hook", &args);
    }

    /// Sets or replaces a hook with the given command sequence.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name, scope mismatch, invalid command text, or a failed tmux update.
    pub fn set(&self, hook: &str, command: &CommandSequence) -> Result<()> {
        let cmd = self.set_command(hook, command)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Appends a command to an existing hook (`set-hook -a`).
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name, scope mismatch, invalid command text, or a failed tmux update.
    pub fn append(&self, hook: &str, command: &CommandSequence) -> Result<()> {
        self.validate_hook(hook)?;

        let mut args = vec!["-a".to_string()];
        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());
        args.push(command.to_command_text()?);

        let cmd = Command::with_args("set-hook", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Unsets/removes a hook definition (`set-hook -u`).
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name, scope mismatch, or a failed tmux update.
    pub fn unset(&self, hook: &str) -> Result<()> {
        let cmd = self.unset_command(hook)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Executes the hook command immediately (`set-hook -R`).
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or NUL-containing hook name, scope mismatch, or if tmux refuses to run the hook.
    pub fn run(&self, hook: &str) -> Result<()> {
        self.validate_hook(hook)?;

        let mut args = vec!["-R".to_string()];
        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }
        args.push(hook.to_string());

        let cmd = Command::with_args("set-hook", &args)?;
        self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;
        return Ok(());
    }

    /// Lists all hooks defined in this scope.
    ///
    /// # Errors
    ///
    /// Returns an error if tmux cannot list the hooks or a returned hook record is malformed.
    pub fn list(&self) -> Result<Vec<HookEntry>> {
        let mut out = self.list_entries(&[])?;

        if self.flag == Some("-g") && self.target_id.is_none() {
            out.extend(self.list_entries(&["-w"])?);
        }
        return Ok(out);
    }

    fn list_entries(&self, extra_flags: &[&str]) -> Result<Vec<HookEntry>> {
        let mut args = Vec::new();

        if let Some(f) = self.flag {
            args.push(f.to_string());
        }
        for flag in extra_flags {
            args.push((*flag).to_string());
        }
        if let Some(t) = &self.target_id {
            args.push("-t".to_string());
            args.push(t.clone());
        }

        let cmd = Command::with_args("show-hooks", &args)?;
        let res = self.server.run_checked(
            &cmd,
            RunOptions {
                start: StartPolicy::ExistingOnly,
                input: None,
            },
        )?;

        let output_str = res.stdout_string()?;
        let mut out = Vec::new();

        for line in output_str.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((name, command)) = trimmed.split_once(' ') {
                out.push(HookEntry {
                    name: name.to_string(),
                    command: command.to_string(),
                });
            }
        }

        return Ok(out);
    }
}

impl Server {
    /// Registers a binding, or updates its note/repeat flag without replacing commands.
    ///
    /// # Errors
    /// Returns an error for invalid input or a rejected guarded mutation.
    pub fn bind(
        &self,
        table: &str,
        key: &Key,
        commands: &CommandSequence,
        opts: BindOptions,
    ) -> Result<()> {
        validate_table(table)?;

        validate_key(key)?;
        if opts
            .note
            .as_deref()
            .is_some_and(|note| return !valid_string(note))
        {
            return Err(Error::InvalidArgument("invalid binding note".to_string()));
        }
        let note = opts.note.as_deref().filter(|note| return !note.is_empty());
        if commands.is_empty() && note.is_none() && !opts.clear_note && !opts.repeat {
            return Err(Error::InvalidArgument("empty binding commands".to_string()));
        }
        let mut args = vec!["-T".to_string(), table.to_string()];
        if opts.repeat {
            args.push("-r".to_string());
        }
        if let Some(note) = note {
            args.extend(["-N".to_string(), note.to_string()]);
        } else if opts.clear_note {
            args.extend(["-N".to_string(), String::new()]);
        }
        args.extend(["--".to_string(), key.to_string()]);
        if !commands.is_empty() {
            args.push(commands.to_command_text()?);
        }
        self.run_checked(&Command::with_args("bind-key", &args)?, existing())?;
        return Ok(());
    }

    /// Removes one binding or all bindings in an optional table.
    ///
    /// # Errors
    /// Returns an error for invalid input or a rejected guarded mutation.
    pub fn unbind(
        &self,
        table: Option<&str>,
        key: Option<&Key>,
        opts: UnbindOptions,
    ) -> Result<()> {
        if let Some(table) = table {
            validate_table(table)?;
        }
        if let Some(key) = key {
            validate_key(key)?;
        } else if !opts.all {
            return Err(Error::InvalidArgument("unbind requires a key".to_string()));
        }

        let mut args = Vec::new();

        if opts.all {
            args.push("-a".to_string());
        }
        if opts.quiet {
            args.push("-q".to_string());
        }
        if let Some(table) = table {
            args.extend(["-T".to_string(), table.to_string()]);
        }
        if !opts.all
            && let Some(key) = key
        {
            args.extend(["--".to_string(), key.to_string()]);
        }
        self.run_checked(&Command::with_args("unbind-key", &args)?, existing())?;
        return Ok(());
    }

    /// Lists bindings in the selected table, or all tables.
    ///
    /// # Errors
    /// Returns an error if querying or decoding fails.
    pub fn bindings(&self, table: Option<&str>) -> Result<Vec<BindingInfo>> {
        return self.find_bindings(BindingsOptions {
            table: table.map(str::to_string),
            ..BindingsOptions::default()
        });
    }

    /// Finds bindings using tmux's native table and key selection.
    ///
    /// # Errors
    /// Returns an error for invalid input, query failure, or invalid text.
    pub fn find_bindings(&self, opts: BindingsOptions) -> Result<Vec<BindingInfo>> {
        validate_query(&opts)?;

        let budget = OperationBudget::new(self.limits())?;
        let info = self.probe_budget(&budget)?;
        let args = query_args(&opts, false);
        let result = match self.list_binding_keys(&info, &args, &budget) {
            Ok(result) => result,
            Err(error) if binding_query_no_match(&error, &opts) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut bindings: Vec<_> = result
            .stdout_str()?
            .split_terminator('\n')
            .filter_map(parse_binding)
            .collect();
        if opts.notes_only {
            let mut noted: HashMap<String, HashSet<String>> = HashMap::new();
            for binding in &bindings {
                if noted.contains_key(&binding.table) {
                    continue;
                }
                let selection = BindingsOptions {
                    table: Some(binding.table.clone()),
                    prefix: Some(String::new()),
                    ..BindingsOptions::default()
                };
                let mut args = query_args(&selection, true);
                let formatted = info.version.at_least(3, 7);

                if formatted {
                    args.extend([
                        "-F".to_string(),
                        "#{?key_note,#{q|a:key_string},}".to_string(),
                    ]);
                }
                let output = match self.list_binding_keys(&info, &args, &budget) {
                    Ok(result) => result,
                    Err(error) if binding_query_no_match(&error, &selection) => {
                        noted.insert(binding.table.clone(), HashSet::new());
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let keys = if formatted {
                    output
                        .stdout_str()?
                        .split_terminator('\n')
                        .filter_map(|line| return parse_words(line).ok())
                        .filter_map(|words| match words.as_slice() {
                            [key] => return Some(key.clone()),
                            _ => return None,
                        })
                        .collect()
                } else {
                    output
                        .stdout_str()?
                        .split_terminator('\n')
                        .filter_map(|line| return line.trim_start_matches(' ').split_once(' '))
                        .map(|(key, _)| return key.to_string())
                        .collect()
                };
                noted.insert(binding.table.clone(), keys);
            }

            bindings.retain(|binding| {
                return noted
                    .get(&binding.table)
                    .is_some_and(|keys| return keys.contains(binding.key.as_str()));
            });
        }

        if opts.first_match {
            bindings.truncate(1);
        }
        return Ok(bindings);
    }

    /// Lists displayed binding notes.
    ///
    /// # Errors
    /// Returns an error for invalid input, query failure, or invalid text.
    pub fn binding_notes(&self, opts: BindingsOptions) -> Result<Vec<BindingNote>> {
        validate_query(&opts)?;

        let budget = OperationBudget::new(self.limits())?;
        let info = self.probe_budget(&budget)?;
        let output = match self.list_binding_keys(&info, &query_args(&opts, true), &budget) {
            Ok(result) => result,
            Err(error) if binding_query_no_match(&error, &opts) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };

        return Ok(output
            .stdout_str()?
            .split_terminator('\n')
            .filter(|line| return !line.is_empty())
            .map(|line| return parse_binding_note(line, &opts))
            .collect());
    }

    fn list_binding_keys(
        &self,
        info: &ServerInfo,
        args: &[String],
        budget: &OperationBudget,
    ) -> Result<CommandResult> {
        let bound = self.with_bound_identity(info.identity.clone());
        let execute = |name: &str, args: &[String]| {
            let command = Command::with_args(name, args)?;
            let guarded = guard::wrap(
                &CommandSequence::new(vec![command]),
                &GuardSet::new(&info.identity),
            )?;
            let mut result = bound
                .run_dispatched(
                    &CommandSequence::new(vec![guarded]),
                    existing(),
                    budget,
                    ReplyMode::Raw,
                )
                .map_err(|error| return error.relabel_command(name))?;
            guard::unwrap(&mut result, GuardScope::Server)?;
            result.check_success(name)?;

            return Ok(result);
        };
        if info.version.major != 3 || info.version.minor != 7 {
            return execute("list-keys", args);
        }
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy)
            .map_err(|error| return Error::protocol_source("binding marker entropy", error))?;

        let mut marker = String::from("TRST-KEYS-");
        for byte in entropy {
            for digit in [byte >> 4, byte & 15] {
                marker.push(char::from(if digit < 10 {
                    b'0' + digit
                } else {
                    b'a' + digit - 10
                }));
            }
        }

        marker.push('\t');

        let mut marked_args = args.to_vec();
        if let Some(value) = marked_args
            .windows(2)
            .position(|args| return args.first().is_some_and(|arg| return arg == "-F"))
            .and_then(|index| return marked_args.get_mut(index + 1))
        {
            *value = format!("{marker}{value}");
        } else {
            marked_args.splice(
                0..0,
                ["-F".to_string(), format!("{marker}{LIST_KEYS_TEMPLATE}")],
            );
        }
        let mut result = execute("list-keys", &marked_args)?;
        if result.stdout.is_empty() {
            result = execute("show-messages", &[])?;

            let mut output = Vec::new();
            for line in decode_messages(&result.stdout)? {
                if let Some((_, rest)) = line.split_once(&marker) {
                    output.extend_from_slice(rest.as_bytes());
                    output.push(b'\n');
                }
            }
            result.stdout = output;
        } else {
            result.stdout = marked_lines(&result.stdout, marker.as_bytes());
        }
        return Ok(result);
    }

    /// Returns a [`HookScope`] for global hooks.
    #[must_use]
    pub fn global_hooks(&self) -> HookScope {
        return HookScope::global(self.clone());
    }
}

const LIST_KEYS_TEMPLATE: &str = "#{?notes_only,#{key_prefix} #{p|#{key_string_width}:key_string} #{?key_note,#{key_note},#{key_command}},bind-key #{?key_has_repeat,#{?key_repeat,-r,  },} -T #{p|#{key_table_width}:key_table} #{p|#{key_string_width}:#{q|a:key_string}} #{key_command}}";

fn existing() -> RunOptions {
    return RunOptions {
        start: StartPolicy::ExistingOnly,
        input: None,
    };
}

fn validate_table(table: &str) -> Result<()> {
    if table.is_empty()
        || !table
            .bytes()
            .all(|byte| return byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'@'))
    {
        return Err(Error::InvalidArgument("invalid key table".to_string()));
    }
    return Ok(());
}

fn validate_key(key: &Key) -> Result<()> {
    if !key.is_valid() {
        return Err(Error::InvalidArgument("invalid key".to_string()));
    }
    return Ok(());
}

fn validate_query(opts: &BindingsOptions) -> Result<()> {
    if let Some(table) = &opts.table {
        validate_table(table)?;
    }
    if let Some(key) = &opts.key {
        validate_key(key)?;
    }
    if opts
        .prefix
        .as_deref()
        .is_some_and(|prefix| return !valid_string(prefix))
    {
        return Err(Error::InvalidArgument("invalid binding prefix".to_string()));
    }
    return Ok(());
}

fn query_args(opts: &BindingsOptions, notes: bool) -> Vec<String> {
    let mut args = Vec::new();

    if notes {
        args.push("-N".to_string());
        if opts.first_match {
            args.push("-1".to_string());
        }
    }
    if let Some(table) = &opts.table {
        args.extend(["-T".to_string(), table.clone()]);
    }
    if notes && let Some(prefix) = &opts.prefix {
        args.extend(["-P".to_string(), prefix.clone()]);
    }
    if let Some(key) = &opts.key {
        args.extend(["--".to_string(), key.to_string()]);
    }
    return args;
}

fn binding_query_no_match(error: &Error, opts: &BindingsOptions) -> bool {
    if !matches!(error.root_cause(), Error::CommandFailed) {
        return false;
    }
    let Error::Command {
        command, result, ..
    } = error
    else {
        return false;
    };
    if command != "list-keys" || !result.stdout.is_empty() {
        return false;
    }
    let message = result.stderr.strip_suffix(b"\n").unwrap_or(&result.stderr);

    return opts
        .table
        .as_ref()
        .is_some_and(|table| return message == format!("table {table} doesn't exist").as_bytes())
        || opts
            .key
            .as_ref()
            .is_some_and(|key| return message == format!("unknown key: {key}").as_bytes());
}

fn marked_lines(stdout: &[u8], marker: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    for line in stdout.split(|byte| return *byte == b'\n') {
        if let Some(index) = line
            .windows(marker.len())
            .position(|part| return part == marker)
            && let Some(rest) = line.get(index + marker.len()..)
        {
            output.extend_from_slice(rest);
            output.push(b'\n');
        }
    }

    return output;
}

fn parse_binding(raw: &str) -> Option<BindingInfo> {
    let (name, mut rest) = next_word(raw).ok()??;
    if name != "bind-key" {
        return None;
    }
    let mut table = "prefix".to_string();
    let mut repeat = false;
    let key = loop {
        let (word, next) = next_word(rest).ok()??;
        rest = next;

        match word.as_str() {
            "-r" => repeat = true,
            "-n" => table = "root".to_string(),
            "-T" | "-N" => {
                let (value, next) = next_word(rest).ok()??;
                rest = next;

                if word == "-T" {
                    table = value;
                }
            }
            "--" => {
                let (value, next) = next_word(rest).ok()??;
                rest = next;
                break Key::new(value).ok()?;
            }
            _ => break Key::new(word).ok()?,
        }
    };
    validate_table(&table).ok()?;

    let payload = rest.trim_start_matches([' ', '\t']);
    if payload.is_empty() {
        return None;
    }
    let sequence = (|| {
        let parts = split_binding_sequence(payload).ok()?;
        if parts.is_empty() {
            return None;
        }
        let mut commands = Vec::with_capacity(parts.len());

        for part in parts {
            let words = parse_words(&part).ok()?;
            let (name, args) = words.split_first()?;
            commands.push(Command::with_args(name, args).ok()?);
        }
        return Some(CommandSequence::new(commands));
    })();

    return Some(BindingInfo {
        table,
        key,
        repeat,
        payload: CommandPayload {
            raw: payload.to_string(),
            sequence,
        },
        raw: raw.to_string(),
    });
}

fn parse_binding_note(raw: &str, opts: &BindingsOptions) -> BindingNote {
    let (key, note) = if let Some((prefix, rest)) = opts
        .prefix
        .as_deref()
        .filter(|prefix| return !prefix.is_empty())
        .and_then(|prefix| return raw.strip_prefix(prefix).map(|rest| return (prefix, rest)))
    {
        let rest = rest.trim_start_matches(' ');
        let (key, note) = rest.split_once(' ').unwrap_or((rest, ""));
        (
            format!("{prefix}{key}").trim().to_string(),
            note.trim().to_string(),
        )
    } else if let Some((key, note)) = raw.split_once("  ") {
        (key.trim().to_string(), note.trim().to_string())
    } else if let Some((before, key, after)) = opts.key.as_ref().and_then(|key| {
        return raw
            .split_once(key.as_str())
            .map(|(before, after)| return (before, key, after));
    }) {
        (
            format!("{before}{key}").trim().to_string(),
            after.trim().to_string(),
        )
    } else {
        let (first, rest) = raw.split_once(' ').unwrap_or((raw, ""));
        if let Some((second, note)) = rest.split_once(' ') {
            (format!("{first} {second}"), note.to_string())
        } else {
            (first.to_string(), rest.to_string())
        }
    };
    return BindingNote {
        raw: raw.to_string(),
        key,
        note,
    };
}

#[cfg(test)]
mod binding_tests {
    use super::*;

    #[test]
    fn binding_header_preserves_unsupported_payload() {
        let line = r##"bind-key -r -T prefix "C-x" if-shell "#{pane_active}" { display-message "$HOME" }"##;
        let binding = parse_binding(line).unwrap();
        assert_eq!(binding.table, "prefix");
        assert_eq!(binding.key, Key::new("C-x").unwrap());
        assert!(binding.repeat);
        assert_eq!(binding.raw(), line);
        assert_eq!(
            binding.payload.raw(),
            r##"if-shell "#{pane_active}" { display-message "$HOME" }"##
        );
        assert!(!binding.parsed());
    }

    #[test]
    fn binding_payload_handles_escaped_separator() {
        let binding =
            parse_binding(r"bind-key -n F1 display-message one \; display-message two").unwrap();
        let commands = binding.payload.commands().unwrap();
        assert_eq!(binding.table, "root");
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[1].name(), "display-message");
    }

    #[test]
    fn hook_scope_rejects_wider_scoped_hooks() {
        use crate::config::Config;

        let server = Server::new(Config::new().socket_name("rstmux-unit-unused")).unwrap();
        let win_scope = HookScope::window(server.clone(), WindowId::new("@0").unwrap());
        let pane_scope = HookScope::pane(server, PaneId::new("%0").unwrap());

        for hook in [
            "after-new-window",
            "after-split-window[0]",
            "session-created",
            "client-attached",
            "alert-bell",
            "window-linked",
            "window-unlinked",
        ] {
            assert!(
                matches!(
                    win_scope.validate_hook(hook),
                    Err(Error::InvalidArgument(_))
                ),
                "window scope accepted {hook}"
            );
            assert!(
                matches!(
                    pane_scope.validate_hook(hook),
                    Err(Error::InvalidArgument(_))
                ),
                "pane scope accepted {hook}"
            );
        }

        for hook in ["window-renamed", "window-resized[0]"] {
            assert!(
                win_scope.validate_hook(hook).is_ok(),
                "window scope rejected {hook}"
            );
            assert!(
                matches!(
                    pane_scope.validate_hook(hook),
                    Err(Error::InvalidArgument(_))
                ),
                "pane scope accepted {hook}"
            );
        }

        for hook in ["pane-died", "pane-exited[0]"] {
            assert!(win_scope.validate_hook(hook).is_ok());
            assert!(pane_scope.validate_hook(hook).is_ok());
        }
    }
}
