//! Immutable tmux commands, sequences, execution options, and command line parser.

use crate::config::StartPolicy;
use crate::config::{Config, LogLevel, Socket, Utf8Mode};
use crate::error::{Error, Result};
use crate::wire::{
    escape_argv, parse_words, quote_command_text, split_sequence, valid_command_name, valid_string,
};
use std::iter::Peekable;
use std::path::PathBuf;
use std::slice::Iter as SliceIter;
use std::str::{Chars, from_utf8};
use std::vec::IntoIter as VecIntoIter;

/// A fluent builder for constructing a [`Command`].
#[derive(Debug, Clone)]
pub struct CommandBuilder {
    name: String,
    args: Vec<String>,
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
        self.args.push(arg.into());
        return self;
    }

    /// Appends multiple arguments to the builder.
    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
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
            if !valid_string(a) {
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

/// An immutable, validated tmux command with literal string arguments.
///
/// Arguments are safely escaped and not evaluated by a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    name: String,
    args: Vec<String>,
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
        self.args.push(s.to_string());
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
            self.args.push(s.to_string());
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
    pub fn args(&self) -> &[String] {
        return &self.args;
    }

    /// Returns true if this command has a valid name and arguments.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        return valid_command_name(&self.name) && self.args.iter().all(|a| return valid_string(a));
    }

    /// Returns true if this command has a valid name and arguments.
    #[must_use]
    pub fn valid(&self) -> bool {
        return self.is_valid();
    }

    /// Formats the command into argv tokens with escaped trailing semicolons.
    #[must_use]
    pub fn wire_args(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.args.len().saturating_add(1));
        out.push(self.name.clone());

        for a in &self.args {
            out.push(escape_argv(a));
        }
        return out;
    }

    /// Formats the command for the line-oriented control wire, quoting arguments with special characters.
    ///
    /// # Errors
    ///
    /// Returns an error if an argument cannot be represented safely in tmux command text.
    pub fn to_control_line(&self) -> Result<String> {
        let mut tokens = Vec::with_capacity(self.args.len().saturating_add(1));
        tokens.push(self.name.clone());

        for a in &self.args {
            if !a.is_empty()
                && a.bytes()
                    .all(|b| return b.is_ascii_alphanumeric() || b"-_./:@=+".contains(&b))
            {
                tokens.push(a.clone());
            } else {
                tokens.push(quote_command_text(a)?);
            }
        }

        return Ok(tokens.join(" "));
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
    pub fn to_wire_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (idx, cmd) in self.commands.iter().enumerate() {
            if idx > 0 {
                out.push(";".to_string());
            }
            out.extend(cmd.wire_args());
        }
        return out;
    }

    pub(crate) fn to_command_text(&self) -> Result<String> {
        let commands = self
            .commands
            .iter()
            .map(Command::to_control_line)
            .collect::<Result<Vec<_>>>()?;
        return Ok(commands.join(" ; "));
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
    // tmux has no distinct exit code for an absent daemon. Classify only its
    // specific connection diagnostics; preserve all other command failures.
    pub(crate) fn server_absent(&self) -> bool {
        if self.exit_code == Some(0) {
            return false;
        }
        let stderr = String::from_utf8_lossy(&self.stderr);
        let message = stderr.trim();

        // Permission failures mean a daemon may exist but is not reachable by this user.
        if message.contains("Permission denied") || message.contains("Operation not permitted") {
            return false;
        }
        return message.starts_with("no server running on ")
            || message.starts_with("error connecting to ");
    }

    pub(crate) fn check_success(&self, command: &str) -> Result<()> {
        if self.exit_code == Some(0) {
            return Ok(());
        }
        if self.server_absent() {
            return Err(Error::NoServer);
        }
        let stderr = String::from_utf8_lossy(&self.stderr);
        let message = stderr.trim();
        const NOT_FOUND: [&str; 7] = [
            "can't find pane:",
            "can't find window:",
            "can't find session:",
            "can't find client:",
            "no such session:",
            "no such buffer:",
            "no buffer ",
        ];
        if let Some(target) = NOT_FOUND
            .iter()
            .find_map(|prefix| return message.strip_prefix(prefix))
        {
            return Err(Error::NotFound(target.trim().to_string()));
        }
        if let Some(target) = message.strip_prefix("duplicate session: ") {
            return Err(Error::AlreadyExists(target.trim().to_string()));
        }
        if let Some(target) = message.strip_prefix("multiple sessions: ") {
            return Err(Error::AmbiguousTarget(target.trim().to_string()));
        }
        if let Some(target) = message.strip_prefix("ambiguous ") {
            return Err(Error::AmbiguousTarget(target.trim().to_string()));
        }
        return Err(Error::CommandFailed {
            command: command.to_string(),
            exit_code: self.exit_code,
            stderr: stderr.into_owned(),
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
pub fn parse_command_line(args: &[String]) -> Result<ParsedCommandLine> {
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
            Some(s) => s.as_str(),
            None => break,
        };

        if arg == "--" {
            cmd_start_idx = i.saturating_add(1);
            break;
        }

        if !arg.starts_with('-') || arg == "-" {
            cmd_start_idx = i;
            break;
        }

        let flag_body = arg.strip_prefix('-').ok_or_else(|| {
            return Error::InvalidArgument("invalid root flag".to_string());
        })?;
        let mut chars = flag_body.chars().peekable();

        while let Some(c) = chars.next() {
            match c {
                '2' => config.colors_256 = true,
                'l' => config.login_shell = true,
                'u' => config.utf8 = Utf8Mode::Force,
                'N' => start_policy = StartPolicy::ExistingOnly,
                'v' => verbose_count = verbose_count.saturating_add(1),
                'D' => action = RootActionKind::Foreground,
                'h' => action = RootActionKind::Help,
                'V' => action = RootActionKind::Version,
                'C' => {
                    control_count = control_count.saturating_add(1);
                    action = RootActionKind::Control;
                }
                'L' => {
                    let val = get_flag_value(&mut chars, args, &mut i)?;
                    config.socket = Some(Socket::Name(val));
                    break;
                }
                'S' => {
                    let val = get_flag_value(&mut chars, args, &mut i)?;
                    config.socket = Some(Socket::Path(PathBuf::from(val)));
                    break;
                }
                'f' => {
                    let val = get_flag_value(&mut chars, args, &mut i)?;
                    config.config_file = Some(PathBuf::from(val));
                    break;
                }
                'c' => {
                    let val = get_flag_value(&mut chars, args, &mut i)?;
                    shell_command = Some(val);
                    action = RootActionKind::Shell;
                    break;
                }
                'T' => {
                    let val = get_flag_value(&mut chars, args, &mut i)?;
                    config.terminal_features = val.split(',').map(String::from).collect();
                    break;
                }
                other => {
                    return Err(Error::InvalidArgument(format!(
                        "unknown root flag: -{other}"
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

fn get_flag_value(
    chars: &mut Peekable<Chars<'_>>,
    args: &[String],
    idx: &mut usize,
) -> Result<String> {
    let remainder: String = chars.collect();
    if !remainder.is_empty() {
        return Ok(remainder);
    }

    *idx = idx.saturating_add(1);
    match args.get(*idx) {
        Some(val) if !val.is_empty() => return Ok(val.clone()),
        Some(_) => return Err(Error::InvalidArgument("empty flag argument".to_string())),
        None => return Err(Error::InvalidArgument("missing flag argument".to_string())),
    }
}

// Mirrors tmux's cmd_parse_from_arguments: an argument ending in an unescaped `;`
// ends the current command, and a trailing `\;` is a literal semicolon.
fn parse_command_tokens(tokens: &[String]) -> Result<CommandSequence> {
    let mut cmds = Vec::new();
    let mut current_words: Vec<String> = Vec::new();

    for token in tokens {
        let (word, ends_command) = token.strip_suffix(';').map_or_else(
            || return (token.clone(), false),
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
    use super::*;

    #[test]
    fn test_command_new_valid() {
        let cmd = Command::with_args("new-session", &["-d", "-s", "my-session"]).unwrap();
        assert_eq!(cmd.name(), "new-session");
        assert_eq!(cmd.args(), &["-d", "-s", "my-session"]);
        assert!(cmd.is_valid());

        let no_arg_cmd = Command::new("detach-client").unwrap();
        assert_eq!(no_arg_cmd.name(), "detach-client");
        assert!(no_arg_cmd.args().is_empty());

        let built = Command::builder("display-message")
            .arg("-p")
            .arg("hello")
            .build()
            .unwrap();
        assert_eq!(built.args(), &["-p", "hello"]);
        assert!(built.is_valid());

        let mut mut_cmd = Command::new("display-message").unwrap();
        mut_cmd.arg("-p").unwrap().arg("hello").unwrap();
        assert_eq!(mut_cmd.args(), &["-p", "hello"]);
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
            assert!(
                matches!(result.check_success("test"), Err(Error::CommandFailed {
                command, exit_code: actual, stderr,
            }) if command == "test" && actual == exit_code && stderr == "bad byte: \u{fffd}")
            );
        }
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
        let args = vec![
            "-2".to_string(),
            "-u".to_string(),
            "-L".to_string(),
            "mysock".to_string(),
            "-vv".to_string(),
            "new-session".to_string(),
            "-d".to_string(),
        ];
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
        let args: Vec<String> = ["new-window;", "display", "-p", r"x\;", ";", "kill-pane"]
            .iter()
            .map(ToString::to_string)
            .collect();
        let parsed = parse_command_line(&args).unwrap();
        let commands = parsed.commands.commands();
        assert_eq!(commands.len(), 3);
        assert_eq!(commands[0].name(), "new-window");
        assert!(commands[0].args().is_empty());
        assert_eq!(commands[1].args(), ["-p", "x;"]);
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
            assert_eq!(seq.commands()[0].args(), want.as_slice());
        }
    }

    #[test]
    fn test_parse_command_line_control() {
        let args = vec!["-CC".to_string(), "attach".to_string()];
        let parsed = parse_command_line(&args).unwrap();
        assert_eq!(parsed.action, RootActionKind::Control);
        assert!(parsed.control_no_echo);
        assert_eq!(parsed.commands.len(), 1);
    }
}
