//! Immutable tmux commands, sequences, execution options, and command line parser.

use std::iter::Peekable;
use std::path::PathBuf;
use std::str::Chars;

pub use crate::config::StartPolicy;
use crate::config::{Config, LogLevel, UTF8Mode};
use crate::error::{Error, Result};
use crate::wire::{
    escape_argv, parse_words, quote_command_text, split_sequence, valid_command_name, valid_string,
};

/// An immutable, validated tmux command with literal string arguments.
///
/// Arguments are safely escaped and not evaluated by a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    name: String,
    args: Vec<String>,
}

impl Command {
    /// Validates and constructs an immutable [`Command`].
    ///
    /// Rejects empty names, invalid command names, and arguments containing embedded NUL bytes.
    pub fn new(name: impl Into<String>, args: &[impl AsRef<str>]) -> Result<Self> {
        let name = name.into();
        if !valid_command_name(&name) {
            return Err(Error::InvalidArgument(format!(
                "invalid command name: {name:?}"
            )));
        }

        let mut validated_args = Vec::with_capacity(args.len());
        for a in args {
            let s = a.as_ref();
            if !valid_string(s) {
                return Err(Error::InvalidArgument(
                    "command argument contains NUL byte".to_string(),
                ));
            }
            validated_args.push(s.to_string());
        }

        return Ok(Self {
            name,
            args: validated_args,
        });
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
    pub fn valid(&self) -> bool {
        return valid_command_name(&self.name) && self.args.iter().all(|a| return valid_string(a));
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
    pub fn to_control_line(&self) -> Result<String> {
        let mut tokens = Vec::with_capacity(self.args.len().saturating_add(1));
        tokens.push(self.name.clone());
        for a in &self.args {
            if a.contains([' ', '\t', '\n', '"', '\'', ';', '\\', '#', '%']) {
                tokens.push(quote_command_text(a)?);
            } else {
                tokens.push(escape_argv(a));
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
    /// Validates and constructs an immutable [`CommandSequence`].
    pub fn new(commands: Vec<Command>) -> Result<Self> {
        for c in &commands {
            if !c.valid() {
                return Err(Error::InvalidArgument(
                    "command in sequence is invalid".to_string(),
                ));
            }
        }
        return Ok(Self { commands });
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

    /// Flattens this command sequence into wire argv tokens separated by `\;`.
    #[must_use]
    pub fn to_wire_args(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (idx, cmd) in self.commands.iter().enumerate() {
            if idx > 0 {
                out.push(r"\;".to_string());
            }
            out.extend(cmd.wire_args());
        }
        return out;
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
    /// Converts stdout bytes to a UTF-8 string.
    pub fn stdout_string(&self) -> Result<String> {
        return String::from_utf8(self.stdout.clone())
            .map_err(|_| return Error::Protocol("command stdout is not valid utf-8".to_string()));
    }

    /// Converts stderr bytes to a UTF-8 string.
    pub fn stderr_string(&self) -> Result<String> {
        return String::from_utf8(self.stderr.clone())
            .map_err(|_| return Error::Protocol("command stderr is not valid utf-8".to_string()));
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
        } else {
            return None;
        }
    }
}

/// Parses a semicolon-delimited compound tmux command string into a [`CommandSequence`].
pub fn parse_sequence(text: &str) -> Result<CommandSequence> {
    let parts = split_sequence(text)?;
    let mut cmds = Vec::with_capacity(parts.len());

    for part in parts {
        let words = parse_words(&part)?;
        if words.is_empty() {
            continue;
        }

        let Some(first) = words.first() else {
            continue;
        };

        let rest_slice = words.get(1..).unwrap_or(&[]);
        let cmd = Command::new(first, rest_slice)?;
        cmds.push(cmd);
    }

    return CommandSequence::new(cmds);
}

/// Extracts native root flags, action kind, and command sequence from a tmux argv slice.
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

        let flag_body = arg.get(1..).unwrap_or("");
        let mut chars = flag_body.chars().peekable();

        while let Some(c) = chars.next() {
            match c {
                '2' => config.colors_256 = true,
                'l' => config.login_shell = true,
                'u' => config.utf8 = UTF8Mode::Force,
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
                    config.socket_name = Some(val);
                    config.socket_path = None;
                    break;
                }
                'S' => {
                    let val = get_flag_value(&mut chars, args, &mut i)?;
                    config.socket_path = Some(PathBuf::from(val));
                    config.socket_name = None;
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
        let remaining = args.get(cmd_start_idx..).unwrap_or(&[]);
        commands = parse_command_tokens(remaining)?;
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

fn parse_command_tokens(tokens: &[String]) -> Result<CommandSequence> {
    let mut cmds = Vec::new();
    let mut current_words = Vec::new();

    for token in tokens {
        if token == ";" || token == r"\;" {
            if current_words.is_empty() {
                return Err(Error::InvalidArgument(
                    "empty command in sequence".to_string(),
                ));
            }
            let first = current_words.first().ok_or_else(|| {
                return Error::InvalidArgument("empty command in sequence".to_string());
            })?;
            let rest_slice = current_words.get(1..).unwrap_or(&[]);
            let cmd = Command::new(first, rest_slice)?;
            cmds.push(cmd);
            current_words.clear();
        } else {
            current_words.push(token.clone());
        }
    }

    if !current_words.is_empty() {
        let first = current_words.first().ok_or_else(|| {
            return Error::InvalidArgument("empty command in sequence".to_string());
        })?;
        let rest_slice = current_words.get(1..).unwrap_or(&[]);
        let cmd = Command::new(first, rest_slice)?;
        cmds.push(cmd);
    }

    return CommandSequence::new(cmds);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_new_valid() {
        let cmd = Command::new("new-session", &["-d", "-s", "my-session"]).unwrap();
        assert_eq!(cmd.name(), "new-session");
        assert_eq!(cmd.args(), &["-d", "-s", "my-session"]);
        assert!(cmd.valid());
    }

    #[test]
    fn test_command_new_invalid() {
        assert!(Command::new("", &["-d"]).is_err());
        assert!(Command::new("bad name", &["-d"]).is_err());
        assert!(Command::new("new-session", &["bad\0arg"]).is_err());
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
        assert_eq!(parsed.config.utf8, UTF8Mode::Force);
        assert_eq!(parsed.config.socket_name.as_deref(), Some("mysock"));
        assert_eq!(parsed.config.log_level, LogLevel::Debug);
        assert_eq!(parsed.action, RootActionKind::Command);
        assert_eq!(parsed.commands.len(), 1);
        assert_eq!(
            parsed.commands.commands().first().unwrap().name(),
            "new-session"
        );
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
