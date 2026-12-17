//! Immutable tmux commands, sequences, execution options, and command line parser.

use crate::config::StartPolicy;
use crate::config::{Config, LogLevel, Socket, Utf8Mode};
use crate::error::{Error, Result};
use crate::wire::argv::{CommandTextSink, append_quoted_command_text};
use crate::wire::{escape_argv, parse_words, split_sequence, valid_command_name, valid_string};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::slice::Iter as SliceIter;
use std::str::from_utf8;
use std::vec::IntoIter as VecIntoIter;

/// A literal semantic-text or native-bytes argument to a tmux command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandArg {
    /// UTF-8 command text.
    Text(String),
    /// Native bytes, such as a filesystem path or an option value, kept without conversion.
    Os(OsString),
}

impl CommandArg {
    /// Returns semantic text, or `None` for a native-bytes argument.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        return match self {
            Self::Text(text) => Some(text),
            Self::Os(_) => None,
        };
    }

    /// Returns this argument without converting native bytes.
    #[must_use]
    pub fn as_os_str(&self) -> &OsStr {
        return match self {
            Self::Text(text) => OsStr::new(text),
            Self::Os(value) => value,
        };
    }

    fn is_valid(&self) -> bool {
        return !self.as_os_str().as_bytes().contains(&0);
    }
}

/// A fluent builder for constructing a [`Command`].
#[derive(Debug, Clone)]
pub struct CommandBuilder {
    name: String,
    args: Vec<CommandArg>,
}

impl CommandBuilder {
    /// Creates a new command builder with the given command name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        return Self {
            name: name.into(),
            args: Vec::new(),
        };
    }

    /// Appends a single argument to the builder.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(CommandArg::Text(arg.into()));
        return self;
    }

    /// Appends multiple arguments to the builder.
    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(
            args.into_iter()
                .map(|arg| return CommandArg::Text(arg.into())),
        );
        return self;
    }

    /// Appends native bytes such as a path, validated when [`Self::build`] is called.
    #[must_use]
    pub fn arg_os(mut self, value: impl Into<OsString>) -> Self {
        self.args.push(CommandArg::Os(value.into()));
        return self;
    }

    /// Validates and constructs the immutable [`Command`].
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid command name or an argument containing NUL.
    pub fn build(self) -> Result<Command> {
        if !valid_command_name(&self.name) {
            return Err(Error::InvalidName {
                kind: "command",
                value: self.name,
            });
        }
        for a in &self.args {
            if !a.is_valid() {
                return Err(Error::InvalidArgument(
                    "command argument contains NUL byte".to_string(),
                ));
            }
        }
        return Ok(Command {
            name: self.name,
            args: self.args,
        });
    }
}

/// An immutable, validated tmux command with literal text and native path arguments.
///
/// Arguments are safely escaped and not evaluated by a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    name: String,
    args: Vec<CommandArg>,
}

impl Command {
    /// Validates and constructs an immutable [`Command`] without arguments.
    /// Returns a fluent builder for constructing a [`Command`].
    #[must_use]
    pub fn builder(name: impl Into<String>) -> CommandBuilder {
        return CommandBuilder::new(name);
    }

    /// Validates and constructs an immutable [`Command`] without arguments.
    ///
    /// Rejects empty names and invalid command names.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if the command name is empty or contains invalid characters.
    pub fn new(name: impl Into<String>) -> Result<Self> {
        let name = name.into();
        if !valid_command_name(&name) {
            return Err(Error::InvalidArgument(format!(
                "invalid command name: {name:?}"
            )));
        }

        return Ok(Self {
            name,
            args: Vec::new(),
        });
    }

    /// Constructs an immutable [`Command`] with initial arguments.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid command name or an argument containing NUL.
    pub fn with_args(name: impl Into<String>, args: &[impl AsRef<str>]) -> Result<Self> {
        let mut cmd = Self::new(name)?;
        cmd.add_args(args)?;
        return Ok(cmd);
    }

    /// Appends a single argument to the command in place.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if the argument contains NUL.
    pub fn arg(&mut self, arg: impl AsRef<str>) -> Result<&mut Self> {
        let s = arg.as_ref();
        if !valid_string(s) {
            return Err(Error::InvalidArgument(
                "command argument contains NUL byte".to_string(),
            ));
        }
        self.args.push(CommandArg::Text(s.to_string()));
        return Ok(self);
    }

    /// Appends a native-bytes argument, such as a path, without Unicode conversion.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`] if the value contains NUL.
    pub fn arg_os(&mut self, value: impl AsRef<OsStr>) -> Result<&mut Self> {
        let value = value.as_ref();
        if value.as_bytes().contains(&0) {
            return Err(Error::InvalidArgument(
                "command argument contains NUL byte".to_string(),
            ));
        }
        self.args.push(CommandArg::Os(value.to_owned()));
        return Ok(self);
    }

    pub(crate) fn arg_value(&mut self, arg: CommandArg) -> Result<&mut Self> {
        if !arg.is_valid() {
            return Err(Error::InvalidArgument(
                "command argument contains NUL byte".to_string(),
            ));
        }
        self.args.push(arg);
        return Ok(self);
    }

    fn add_args(&mut self, new_args: &[impl AsRef<str>]) -> Result<()> {
        for a in new_args {
            let s = a.as_ref();
            if !valid_string(s) {
                return Err(Error::InvalidArgument(
                    "command argument contains NUL byte".to_string(),
                ));
            }
            self.args.push(CommandArg::Text(s.to_string()));
        }
        return Ok(());
    }

    /// Returns the command name.
    #[must_use]
    pub fn name(&self) -> &str {
        return &self.name;
    }

    /// Returns the slice of command arguments.
    #[must_use]
    pub fn args(&self) -> &[CommandArg] {
        return &self.args;
    }

    /// Returns true if this command has a valid name and arguments.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        return valid_command_name(&self.name) && self.args.iter().all(CommandArg::is_valid);
    }

    /// Returns true if this command has a valid name and arguments.
    #[must_use]
    pub fn valid(&self) -> bool {
        return self.is_valid();
    }

    /// Formats the command into argv tokens with escaped trailing semicolons.
    #[must_use]
    pub fn wire_args(&self) -> Vec<OsString> {
        let mut out = Vec::with_capacity(self.args.len().saturating_add(1));
        out.push(OsString::from(&self.name));

        for a in &self.args {
            out.push(escape_argv(a.as_os_str()));
        }
        return out;
    }

    /// Formats the command for the line-oriented control wire, quoting arguments with special characters.
    ///
    /// # Errors
    ///
    /// Returns an error if an argument cannot be represented safely in tmux command text.
    pub fn to_control_line(&self) -> Result<String> {
        let mut out = String::new();
        self.append_control_line(&mut out)?;
        return Ok(out);
    }

    pub(crate) fn append_control_line(&self, out: &mut impl CommandTextSink) -> Result<()> {
        out.append(&self.name)?;
        for arg in &self.args {
            out.append(" ")?;
            if let Some(text) = arg.as_os_str().to_str().filter(|text| {
                return !text.is_empty()
                    && text.bytes().all(|byte| {
                        return byte.is_ascii_alphanumeric() || b"-_./:@=+".contains(&byte);
                    });
            }) {
                out.append(text)?;
            } else {
                append_quoted_command_text(out, arg.as_os_str())?;
            }
        }
        return Ok(());
    }
}

/// An immutable, validated sequence of tmux commands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandSequence {
    commands: Vec<Command>,
}

impl CommandSequence {
    /// Constructs an immutable [`CommandSequence`] from validated commands.
    #[must_use]
    pub fn new(commands: impl Into<Vec<Command>>) -> Self {
        return Self {
            commands: commands.into(),
        };
    }

    /// Returns the slice of validated commands in this sequence.
    #[must_use]
    pub fn commands(&self) -> &[Command] {
        return &self.commands;
    }

    /// Returns true if the sequence contains no commands.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        return self.commands.is_empty();
    }

    /// Returns the number of commands in this sequence.
    #[must_use]
    pub fn len(&self) -> usize {
        return self.commands.len();
    }

    /// Flattens this command sequence into wire argv tokens separated by `;`.
    ///
    /// tmux's argv parser treats a trailing `;` as a command separator and a trailing
    /// `\;` as a literal semicolon, so each argument is escaped by [`Command::wire_args`].
    #[must_use]
    pub fn to_wire_args(&self) -> Vec<OsString> {
        let mut out = Vec::new();
        for (idx, cmd) in self.commands.iter().enumerate() {
            if idx > 0 {
                out.push(OsString::from(";"));
            }
            out.extend(cmd.wire_args());
        }
        return out;
    }

    pub(crate) fn to_command_text(&self) -> Result<String> {
        let mut out = String::new();
        self.append_command_text(&mut out)?;
        return Ok(out);
    }

    pub(crate) fn append_command_text(&self, out: &mut impl CommandTextSink) -> Result<()> {
        for (index, command) in self.commands.iter().enumerate() {
            if index != 0 {
                out.append(" ; ")?;
            }
            command.append_control_line(out)?;
        }
        return Ok(());
    }
}

impl FromIterator<Command> for CommandSequence {
    fn from_iter<T: IntoIterator<Item = Command>>(iter: T) -> Self {
        return Self {
            commands: iter.into_iter().collect(),
        };
    }
}

impl IntoIterator for CommandSequence {
    type Item = Command;
    type IntoIter = VecIntoIter<Command>;

    fn into_iter(self) -> Self::IntoIter {
        return self.commands.into_iter();
    }
}

impl<'sequence> IntoIterator for &'sequence CommandSequence {
    type Item = &'sequence Command;
    type IntoIter = SliceIter<'sequence, Command>;

    fn into_iter(self) -> Self::IntoIter {
        return self.commands.iter();
    }
}

impl From<Vec<Command>> for CommandSequence {
    fn from(commands: Vec<Command>) -> Self {
        return Self::new(commands);
    }
}

/// Captures bounded output and termination status from a command execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    /// Standard output bytes, capped by configured limit.
    pub stdout: Vec<u8>,
    /// Standard error bytes, capped by configured limit.
    pub stderr: Vec<u8>,
    /// Process exit code, or None if terminated by signal or in control mode.
    pub exit_code: Option<i32>,
}

impl CommandResult {
    // tmux has no distinct exit code for an absent daemon.
    pub(crate) fn server_absent(&self) -> bool {
        if self.exit_code == Some(0) {
            return false;
        }
        let message = self.stderr.trim_ascii();
        return message.starts_with(b"no server running on ")
            || (message.starts_with(b"error connecting to ")
                && !Self::connection_permission_denied(message));
    }

    fn connection_permission_denied(message: &[u8]) -> bool {
        return message.starts_with(b"error connecting to ")
            && (message.ends_with(b"(Permission denied)")
                || message.ends_with(b"(Operation not permitted)"));
    }

    pub(crate) fn check_success(&self, command: &str) -> Result<()> {
        if self.exit_code == Some(0) {
            return Ok(());
        }
        let message = self.stderr.trim_ascii();
        let text = |value: &[u8]| return String::from_utf8_lossy(value.trim_ascii()).into_owned();
        let source = if Self::connection_permission_denied(message) {
            Error::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "tmux connection permission denied",
            ))
        } else if self.server_absent() {
            Error::NoServer
        } else if let Some(target) = [
            b"can't find pane:".as_slice(),
            b"can't find window:",
            b"can't find session:",
            b"can't find client:",
            b"no such session:",
            b"no such buffer:",
            b"no buffer ",
        ]
        .iter()
        .find_map(|prefix| return message.strip_prefix(*prefix))
        {
            Error::NotFound(text(target))
        } else if let Some(target) = message.strip_prefix(b"duplicate session: ") {
            Error::AlreadyExists(text(target))
        } else if let Some(target) = message.strip_prefix(b"multiple sessions: ") {
            Error::AmbiguousTarget(text(target))
        } else if let Some(target) = message.strip_prefix(b"ambiguous ") {
            Error::AmbiguousTarget(text(target))
        } else if message == b"client is read-only" {
            Error::TransportUnsupported("client is read-only".to_string())
        } else {
            Error::CommandFailed
        };

        return Err(Error::Command {
            command: command.to_string(),
            result: Box::new(self.clone()),
            source: Box::new(source),
        });
    }

    /// Returns a borrowed reference to stdout as a UTF-8 string slice without allocating.
    ///
    /// # Errors
    ///
    /// Returns a protocol error if stdout contains invalid UTF-8.
    pub fn stdout_str(&self) -> Result<&str> {
        return from_utf8(&self.stdout).map_err(|source| {
            return Error::protocol_source("command stdout is not valid utf-8", source);
        });
    }

    /// Returns a borrowed reference to stderr as a UTF-8 string slice without allocating.
    ///
    /// # Errors
    ///
    /// Returns a protocol error if stderr contains invalid UTF-8.
    pub fn stderr_str(&self) -> Result<&str> {
        return from_utf8(&self.stderr).map_err(|source| {
            return Error::protocol_source("command stderr is not valid utf-8", source);
        });
    }

    /// Converts stdout bytes to a UTF-8 string by consuming the result without copying.
    ///
    /// # Errors
    ///
    /// Returns a protocol error if stdout contains invalid UTF-8.
    pub fn into_stdout_string(self) -> Result<String> {
        return String::from_utf8(self.stdout).map_err(|source| {
            return Error::protocol_source("command stdout is not valid utf-8", source);
        });
    }

    /// Converts stderr bytes to a UTF-8 string by consuming the result without copying.
    ///
    /// # Errors
    ///
    /// Returns a protocol error if stderr contains invalid UTF-8.
    pub fn into_stderr_string(self) -> Result<String> {
        return String::from_utf8(self.stderr).map_err(|source| {
            return Error::protocol_source("command stderr is not valid utf-8", source);
        });
    }

    /// Converts stdout bytes to a UTF-8 string.
    ///
    /// # Errors
    ///
    /// Returns a protocol error if stdout contains invalid UTF-8.
    pub fn stdout_string(&self) -> Result<String> {
        return self.stdout_str().map(ToString::to_string);
    }

    /// Converts stderr bytes to a UTF-8 string.
    ///
    /// # Errors
    ///
    /// Returns a protocol error if stderr contains invalid UTF-8.
    pub fn stderr_string(&self) -> Result<String> {
        return self.stderr_str().map(ToString::to_string);
    }
}

/// Configures raw command execution against a tmux server endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunOptions {
    /// Controls whether tmux is permitted to auto-spawn a new server daemon if none is listening.
    pub start: StartPolicy,
    /// Supplies bounded standard input bytes for the command execution.
    pub input: Option<Vec<u8>>,
}

/// Specifies the kind of root action requested in a parsed command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RootActionKind {
    /// Default client action without subcommands.
    #[default]
    Default,
    /// Invoked with one or more subcommands.
    Command,
    /// Invoked with `-c shell-command`.
    Shell,
    /// Foreground daemon execution (`-D` flag).
    Foreground,
    /// Help query flag (`-h` flag).
    Help,
    /// Version query flag (`-V` flag).
    Version,
    /// Interactive control mode (`-C` or `-CC` flag).
    Control,
}

/// Captures faithfully parsed root configuration settings, action kind, and command sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCommandLine {
    /// Parsed root configuration settings.
    pub config: Config,
    /// Action kind requested.
    pub action: RootActionKind,
    /// Parsed command sequence when action is Command or Control.
    pub commands: CommandSequence,
    /// Shell command text when action is Shell (`-c` flag).
    pub shell_command: Option<String>,
    /// Whether `-CC` (no echo) was specified for control mode.
    pub control_no_echo: bool,
    /// Whether `-N` was specified on the command line.
    pub start_policy: StartPolicy,
}

impl ParsedCommandLine {
    /// Returns a reference to the single parsed command if exactly one was parsed under `ActionCommand`.
    #[must_use]
    pub fn single_command(&self) -> Option<&Command> {
        if self.action == RootActionKind::Command && self.commands.len() == 1 {
            return self.commands.commands().first();
        }
        return None;
    }
}

/// Parses a semicolon-delimited compound tmux command string into a [`CommandSequence`].
///
/// # Errors
///
/// Returns [`Error::InvalidArgument`] for command text that tmux would expand, malformed quoting, or invalid command names.
pub fn parse_sequence(text: &str) -> Result<CommandSequence> {
    let parts = split_sequence(text)?;
    let mut cmds = Vec::with_capacity(parts.len());

    for part in parts {
        let words = parse_words(&part)?;
        if words.is_empty() {
            continue;
        }

        let Some((first, rest_slice)) = words.split_first() else {
            continue;
        };
        let cmd = Command::with_args(first, rest_slice)?;
        cmds.push(cmd);
    }

    return Ok(CommandSequence::new(cmds));
}

/// Extracts native root flags, action kind, and command sequence from a tmux argv slice.
///
/// # Errors
///
/// Returns an error if root flags, command syntax, or shell command arguments are invalid.
pub fn parse_command_line(args: &[OsString]) -> Result<ParsedCommandLine> {
    let mut config = Config::default();
    let mut action = RootActionKind::Default;
    let mut shell_command = None;
    let mut control_count = 0usize;
    let mut verbose_count = 0usize;
    let mut start_policy = StartPolicy::AllowStart;
    let mut cmd_start_idx = args.len();

    let mut i = 0;

    while i < args.len() {
        let arg = match args.get(i) {
            Some(s) => s.as_bytes(),
            None => break,
        };

        if arg == b"--" {
            cmd_start_idx = i.saturating_add(1);
            break;
        }

        let Some(flags) = arg
            .strip_prefix(b"-")
            .filter(|flags| return !flags.is_empty())
        else {
            cmd_start_idx = i;
            break;
        };

        let mut flags = flags.iter();
        while let Some(&c) = flags.next() {
            match c {
                b'2' => config.colors_256 = true,
                b'l' => config.login_shell = true,
                b'u' => config.utf8 = Utf8Mode::Force,
                b'N' => start_policy = StartPolicy::ExistingOnly,
                b'v' => verbose_count = verbose_count.saturating_add(1),
                b'D' => action = RootActionKind::Foreground,
                b'h' => action = RootActionKind::Help,
                b'V' => action = RootActionKind::Version,
                b'C' => {
                    control_count = control_count.saturating_add(1);
                    action = RootActionKind::Control;
                }
                b'L' => {
                    let val = get_flag_value(flags.as_slice(), args, &mut i)?;
                    config.socket = Some(Socket::Name(flag_text(val)?.to_string()));
                    break;
                }
                b'S' => {
                    let val = get_flag_value(flags.as_slice(), args, &mut i)?;
                    config.socket = Some(Socket::Path(PathBuf::from(val)));
                    break;
                }
                b'f' => {
                    let val = get_flag_value(flags.as_slice(), args, &mut i)?;
                    config.config_file = Some(PathBuf::from(val));
                    break;
                }
                b'c' => {
                    let val = get_flag_value(flags.as_slice(), args, &mut i)?;
                    shell_command = Some(flag_text(val)?.to_string());
                    action = RootActionKind::Shell;
                    break;
                }
                b'T' => {
                    let val = get_flag_value(flags.as_slice(), args, &mut i)?;
                    config.terminal_features =
                        flag_text(val)?.split(',').map(String::from).collect();
                    break;
                }
                other => {
                    return Err(Error::InvalidArgument(format!(
                        "unknown root flag byte: {other:#04x}"
                    )));
                }
            }
        }

        i = i.saturating_add(1);
    }

    config.log_level = match verbose_count {
        0 => LogLevel::None,
        1 => LogLevel::Verbose,
        _ => LogLevel::Debug,
    };
    let control_no_echo = control_count >= 2;

    let mut commands = CommandSequence::default();

    if cmd_start_idx < args.len() {
        if action == RootActionKind::Foreground || action == RootActionKind::Shell {
            return Err(Error::InvalidArgument(
                "command arguments not permitted with -D or -c".to_string(),
            ));
        }
        let remaining = args.get(cmd_start_idx..).ok_or_else(|| {
            return Error::InvalidArgument("invalid command start index".to_string());
        })?;
        commands = parse_command_tokens(remaining)?;

        if commands.is_empty() {
            return Err(Error::InvalidArgument(
                "empty command in sequence".to_string(),
            ));
        }
        if action == RootActionKind::Default {
            action = RootActionKind::Command;
        }
    }

    if (action == RootActionKind::Foreground || action == RootActionKind::Shell)
        && control_count > 0
    {
        return Err(Error::InvalidArgument(
            "incompatible root action flags".to_string(),
        ));
    }
    config.validate()?;

    return Ok(ParsedCommandLine {
        config,
        action,
        commands,
        shell_command,
        control_no_echo,
        start_policy,
    });
}

fn get_flag_value<'args>(
    remainder: &'args [u8],
    args: &'args [OsString],
    idx: &mut usize,
) -> Result<&'args OsStr> {
    if !remainder.is_empty() {
        return Ok(OsStr::from_bytes(remainder));
    }

    *idx = idx.saturating_add(1);
    match args.get(*idx) {
        Some(val) if !val.is_empty() => return Ok(val),
        Some(_) => return Err(Error::InvalidArgument("empty flag argument".to_string())),
        None => return Err(Error::InvalidArgument("missing flag argument".to_string())),
    }
}

fn flag_text(value: &OsStr) -> Result<&str> {
    return value.to_str().ok_or_else(|| {
        return Error::InvalidArgument(
            "semantic root flag argument is not valid UTF-8".to_string(),
        );
    });
}

// Mirrors tmux's cmd_parse_from_arguments: an argument ending in an unescaped `;`
// ends the current command, and a trailing `\;` is a literal semicolon.
fn parse_command_tokens(tokens: &[OsString]) -> Result<CommandSequence> {
    let mut cmds = Vec::new();
    let mut current_words: Vec<String> = Vec::new();

    for token in tokens {
        let token = token.to_str().ok_or_else(|| {
            return Error::InvalidArgument(
                "semantic command argument is not valid UTF-8".to_string(),
            );
        })?;
        let (word, ends_command) = token.strip_suffix(';').map_or_else(
            || return (token.to_string(), false),
            |prefix| {
                return prefix.strip_suffix('\\').map_or_else(
                    || return (prefix.to_string(), true),
                    |escaped| return (format!("{escaped};"), false),
                );
            },
        );

        if !ends_command || !word.is_empty() {
            current_words.push(word);
        }

        if ends_command && !current_words.is_empty() {
            cmds.push(command_from_words(&current_words)?);
            current_words.clear();
        }
    }

    if !current_words.is_empty() {
        cmds.push(command_from_words(&current_words)?);
    }

    return Ok(CommandSequence::new(cmds));
}

fn command_from_words(words: &[String]) -> Result<Command> {
    let (first, rest) = words
        .split_first()
        .ok_or_else(|| return Error::InvalidArgument("empty command in sequence".to_string()))?;
    return Command::with_args(first, rest);
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::path::Path;

    use super::*;

    #[test]
    fn test_command_new_valid() {
        let cmd = Command::with_args("new-session", &["-d", "-s", "my-session"]).unwrap();
        assert_eq!(cmd.name(), "new-session");
        assert_eq!(
            cmd.args()
                .iter()
                .map(CommandArg::as_text)
                .collect::<Vec<_>>(),
            [Some("-d"), Some("-s"), Some("my-session")]
        );
        assert!(cmd.is_valid());

        let no_arg_cmd = Command::new("detach-client").unwrap();
        assert_eq!(no_arg_cmd.name(), "detach-client");
        assert!(no_arg_cmd.args().is_empty());

        let built = Command::builder("display-message")
            .arg("-p")
            .arg("hello")
            .build()
            .unwrap();
        assert_eq!(
            built
                .args()
                .iter()
                .map(CommandArg::as_text)
                .collect::<Vec<_>>(),
            [Some("-p"), Some("hello")]
        );
        assert!(built.is_valid());

        let mut mut_cmd = Command::new("display-message").unwrap();
        mut_cmd.arg("-p").unwrap().arg("hello").unwrap();
        assert_eq!(
            mut_cmd
                .args()
                .iter()
                .map(CommandArg::as_text)
                .collect::<Vec<_>>(),
            [Some("-p"), Some("hello")]
        );
    }

    #[test]
    fn test_command_new_invalid() {
        assert!(Command::new("").is_err());
        assert!(Command::new("bad name").is_err());
        let mut bad_cmd = Command::new("new-session").unwrap();
        assert!(bad_cmd.arg("bad\0arg").is_err());
        assert!(
            Command::builder("new-session")
                .arg("bad\0arg")
                .build()
                .is_err()
        );
        assert!(Command::with_args("new-session", &["bad\0arg"]).is_err());
    }

    #[test]
    fn test_borrowed_and_consuming_output() {
        let res = CommandResult {
            stdout: b"hello world".to_vec(),
            stderr: b"error message".to_vec(),
            exit_code: Some(0),
        };
        assert_eq!(res.stdout_str().unwrap(), "hello world");
        assert_eq!(res.stderr_str().unwrap(), "error message");
        assert_eq!(res.stdout_string().unwrap(), "hello world");
        assert_eq!(res.into_stdout_string().unwrap(), "hello world");
    }

    #[test]
    fn checked_result_preserves_failure_status_and_diagnostics() {
        for exit_code in [Some(1), None] {
            let result = CommandResult {
                stdout: Vec::new(),
                stderr: b"bad byte: \xff".to_vec(),
                exit_code,
            };
            let error = result.check_success("test").unwrap_err();
            assert!(matches!(error.root_cause(), Error::CommandFailed));
            assert_eq!(error.command_result(), Some(&result));
            assert_eq!(error.stderr(), Some(b"bad byte: \xff".as_slice()));
        }
    }

    #[test]
    fn checked_result_classifies_diagnostics_without_losing_bytes() {
        type DiagnosticCase<'diagnostic> = (&'diagnostic [u8], fn(&Error) -> bool);
        let cases: &[DiagnosticCase<'_>] = &[
            (b"no server running on /socket\n", |error| {
                return matches!(error, Error::NoServer);
            }),
            (b"can't find session: Permission denied\xff\n", |error| {
                return matches!(error, Error::NotFound(_));
            }),
            (
                b"error connecting to /socket (Permission denied)\n",
                |error| matches!(error, Error::Io(source) if source.kind() == ErrorKind::PermissionDenied),
            ),
            (b"client is read-only\n", |error| {
                return matches!(error, Error::TransportUnsupported(_));
            }),
        ];
        for (stderr, is_expected) in cases {
            let result = CommandResult {
                stdout: b"partial\xff".to_vec(),
                stderr: stderr.to_vec(),
                exit_code: Some(23),
            };
            let error = result.check_success("display-message").unwrap_err();
            assert!(is_expected(error.root_cause()), "{error:?}");
            assert_eq!(error.command_result(), Some(&result));
            assert_eq!(error.stderr(), Some(*stderr));
        }
    }

    #[test]
    fn nested_envelopes_preserve_primary_outcome_and_results() {
        use crate::error::{Effect, Outcome};
        use crate::input::CaptureResult;

        let command = CommandResult {
            stdout: b"partial".to_vec(),
            stderr: b"failure\xff".to_vec(),
            exit_code: None,
        };
        let capture = CaptureResult {
            output: b"screen".to_vec(),
            title: "title".to_string(),
        };
        let error = Error::Cleanup {
            primary: Box::new(Error::Capture {
                result: Box::new(capture.clone()),
                source: Box::new(Error::Command {
                    command: "capture-pane".to_string(),
                    result: Box::new(command.clone()),
                    source: Box::new(
                        Error::Timeout.into_operation("capture", Outcome::new(Effect::Unknown)),
                    ),
                }),
            }),
            cleanup: Box::new(Error::Closed),
        };
        assert!(matches!(error.root_cause(), Error::Timeout));
        assert_eq!(error.effect(), Effect::Unknown);
        assert_eq!(error.command_result(), Some(&command));
        assert_eq!(error.capture_result(), Some(&capture));
        assert_eq!(error.stderr(), Some(b"failure\xff".as_slice()));
        let translated = error.replace_root_cause(Error::ClientChanged);
        assert!(matches!(translated.root_cause(), Error::ClientChanged));
        assert_eq!(translated.effect(), Effect::Unknown);
        assert_eq!(translated.command_result(), Some(&command));
        assert_eq!(translated.capture_result(), Some(&capture));
    }

    #[test]
    fn test_command_sequence_collect() {
        let cmd1 = Command::new("cmd1").unwrap();
        let cmd2 = Command::new("cmd2").unwrap();
        let seq: CommandSequence = vec![cmd1, cmd2].into_iter().collect();
        assert_eq!(seq.len(), 2);
    }

    #[test]
    fn test_parse_sequence() {
        let seq = parse_sequence("new-session -d ; split-window -h").unwrap();
        assert_eq!(seq.len(), 2);
        assert_eq!(seq.commands().first().unwrap().name(), "new-session");
        assert_eq!(seq.commands().get(1).unwrap().name(), "split-window");
    }

    #[test]
    fn test_parse_command_line_flags() {
        let args: Vec<OsString> = ["-2", "-u", "-L", "mysock", "-vv", "new-session", "-d"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let parsed = parse_command_line(&args).unwrap();
        assert!(parsed.config.colors_256);
        assert_eq!(parsed.config.utf8, Utf8Mode::Force);
        assert_eq!(
            parsed.config.socket,
            Some(Socket::Name("mysock".to_string()))
        );
        assert_eq!(parsed.config.log_level, LogLevel::Debug);
        assert_eq!(parsed.action, RootActionKind::Command);
        assert_eq!(parsed.commands.len(), 1);
        assert_eq!(
            parsed.commands.commands().first().unwrap().name(),
            "new-session"
        );
    }

    #[test]
    fn sequence_argv_uses_plain_separators() {
        let seq = CommandSequence::new(vec![
            Command::with_args("display-message", &["-p", "a;"]).unwrap(),
            Command::with_args("display-message", &["-p", ";"]).unwrap(),
        ]);
        assert_eq!(
            seq.to_wire_args(),
            [
                "display-message",
                "-p",
                r"a\;",
                ";",
                "display-message",
                "-p",
                r"\;"
            ]
        );
    }

    #[test]
    fn argv_split_matches_tmux_trailing_semicolon_rules() {
        let args: Vec<OsString> = ["new-window;", "display", "-p", r"x\;", ";", "kill-pane"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let parsed = parse_command_line(&args).unwrap();
        let commands = parsed.commands.commands();
        assert_eq!(commands.len(), 3);
        assert_eq!(commands[0].name(), "new-window");
        assert!(commands[0].args().is_empty());
        assert_eq!(
            commands[1]
                .args()
                .iter()
                .map(CommandArg::as_text)
                .collect::<Vec<_>>(),
            [Some("-p"), Some("x;")]
        );
        assert_eq!(commands[2].name(), "kill-pane");
    }

    #[test]
    fn parse_sequence_keeps_escaped_semicolons_and_drops_comments() {
        for (input, want) in [
            (r"display-message -p a\;b", vec!["-p", "a;b"]),
            ("display-message -p x # comment ; ignored", vec!["-p", "x"]),
        ] {
            let seq = parse_sequence(input).unwrap();
            assert_eq!(seq.len(), 1, "{input}");
            assert_eq!(
                seq.commands()[0]
                    .args()
                    .iter()
                    .map(CommandArg::as_text)
                    .collect::<Vec<_>>(),
                want.into_iter().map(Some).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_parse_command_line_control() {
        let args = vec![OsString::from("-CC"), OsString::from("attach")];
        let parsed = parse_command_line(&args).unwrap();
        assert_eq!(parsed.action, RootActionKind::Control);
        assert!(parsed.control_no_echo);
        assert_eq!(parsed.commands.len(), 1);
    }

    #[test]
    fn native_path_arguments_preserve_bytes_and_escape_trailing_semicolons() {
        let path = Path::new(OsStr::from_bytes(b"/native/\xff\\;"));
        let mut command = Command::new("load-buffer").unwrap();
        command.arg_os(path).unwrap();
        assert_eq!(command.args()[0].as_text(), None);
        assert_eq!(command.args()[0].as_os_str().as_bytes(), b"/native/\xff\\;");
        assert_eq!(command.wire_args()[1].as_bytes(), b"/native/\xff\\\\;");
        assert_eq!(
            command.to_control_line().unwrap(),
            r#"load-buffer "/native/\377\134;""#
        );
        assert_eq!(
            Command::builder("load-buffer")
                .arg_os(path)
                .build()
                .unwrap(),
            command
        );

        let invalid = Path::new(OsStr::from_bytes(b"/native/\0"));
        assert!(matches!(
            command.arg_os(invalid),
            Err(Error::InvalidArgument(_))
        ));
        assert_eq!(command.args().len(), 1);
        assert!(matches!(
            Command::builder("load-buffer").arg_os(invalid).build(),
            Err(Error::InvalidArgument(_))
        ));
    }

    #[test]
    fn command_sequence_appends_and_counts_native_control_text() {
        let mut first = Command::new("load-buffer").unwrap();
        first.arg("").unwrap().arg("a b").unwrap();
        first
            .arg_os(Path::new(OsStr::from_bytes(b"/native/\xff;")))
            .unwrap();

        let second = Command::with_args("display-message", &["$HOME", "plain"]).unwrap();
        let sequence = CommandSequence::new(vec![first, second]);

        let expected = r#"load-buffer "" "a b" "/native/\377;" ; display-message "\044HOME" plain"#;
        assert_eq!(sequence.to_command_text().unwrap(), expected);
        let mut destination = String::from("prefix:");
        sequence.append_command_text(&mut destination).unwrap();
        assert_eq!(destination, format!("prefix:{expected}"));
        let mut size = 7usize;
        sequence.append_command_text(&mut size).unwrap();
        assert_eq!(size, 7 + expected.len());
    }

    #[test]
    fn root_path_flags_preserve_attached_and_separate_native_bytes() {
        for args in [
            vec![
                OsStr::from_bytes(b"-uS/native/\xff;").to_os_string(),
                OsStr::from_bytes(b"-f/native/\xfe").to_os_string(),
            ],
            vec![
                OsString::from("-uS"),
                OsStr::from_bytes(b"/native/\xff;").to_os_string(),
                OsString::from("-f"),
                OsStr::from_bytes(b"/native/\xfe").to_os_string(),
            ],
        ] {
            let parsed = parse_command_line(&args).unwrap();
            assert_eq!(parsed.config.utf8, Utf8Mode::Force);
            assert_eq!(
                parsed.config.socket,
                Some(Socket::Path(PathBuf::from(OsStr::from_bytes(
                    b"/native/\xff;"
                ))))
            );
            assert_eq!(
                parsed.config.config_file,
                Some(PathBuf::from(OsStr::from_bytes(b"/native/\xfe")))
            );
        }
    }

    #[test]
    fn native_parser_rejects_non_utf8_semantics_and_non_ascii_flags() {
        for args in [
            vec![OsStr::from_bytes(b"-\xff").to_os_string()],
            vec![OsStr::from_bytes(b"-L\xff").to_os_string()],
            vec![OsStr::from_bytes(b"-c\xff").to_os_string()],
            vec![OsStr::from_bytes(b"-T\xff").to_os_string()],
            vec![OsStr::from_bytes(b"display-\xff").to_os_string()],
            vec![
                OsString::from("display-message"),
                OsStr::from_bytes(b"\xff").to_os_string(),
            ],
        ] {
            assert!(matches!(
                parse_command_line(&args),
                Err(Error::InvalidArgument(_))
            ));
        }
    }
}
