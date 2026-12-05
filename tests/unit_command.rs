//! Unit tests covering tmux command creation, sequence parsing, wire argument
//! formatting, control line quoting, and root flag command-line argument parsing.

use std::path::{Path, PathBuf};

use rstmux::command::{
    Command, CommandSequence, ParsedCommandLine, RootActionKind, parse_command_line, parse_sequence,
};
use rstmux::config::{LogLevel, Socket, StartPolicy, Utf8Mode};

/// Helper to convert a string slice into a `Vec<String>` for `parse_command_line`.
fn to_args(args: &[&str]) -> Vec<String> {
    return args.iter().map(|s| return s.to_string()).collect();
}

/// Tests valid command creation, name, args, and valid predicate.
#[test]
fn test_command_new_valid() {
    let cmd = Command::with_args("new-session", &["-d", "-s", "my-session"]).unwrap();
    assert_eq!(cmd.name(), "new-session");
    assert_eq!(cmd.args(), &["-d", "-s", "my-session"]);
    assert!(cmd.is_valid());

    let no_args = Command::new("list-sessions").unwrap();
    assert_eq!(no_args.name(), "list-sessions");
    assert!(no_args.args().is_empty());
    assert!(no_args.is_valid());
}

/// Tests that invalid command names (empty, leading hyphen, spaces, separators, control chars) are rejected.
#[test]
fn test_command_new_invalid_names() {
    assert!(Command::new("").is_err());
    assert!(Command::new("-S").is_err());
    assert!(Command::new("bad name").is_err());
    assert!(Command::new("x;y").is_err());
    assert!(Command::new("x\ny").is_err());
    assert!(Command::new("x\ty").is_err());
    assert!(Command::new("{display}").is_err());
    assert!(Command::new("123bad").is_err());
}

/// Tests that command arguments containing embedded NUL bytes are rejected.
#[test]
fn test_command_new_invalid_arguments_nul() {
    assert!(Command::with_args("send-keys", &["bad\0arg"]).is_err());
    assert!(Command::with_args("send-keys", &["\0"]).is_err());
    assert!(Command::with_args("send-keys", &["valid", "prefix\0suffix"]).is_err());
}

/// Tests that command arguments preserve special characters without modification.
#[test]
fn test_command_valid_arguments_special_chars() {
    let args = ["a;b", "$HOME", "#{pane_id}", "", "two words", "\\;"];
    let cmd = Command::with_args("display-message", &args).unwrap();
    assert_eq!(cmd.args().len(), 6);
    assert_eq!(cmd.args()[0], "a;b");
    assert_eq!(cmd.args()[1], "$HOME");
    assert_eq!(cmd.args()[2], "#{pane_id}");
    assert_eq!(cmd.args()[3], "");
    assert_eq!(cmd.args()[4], "two words");
    assert_eq!(cmd.args()[5], "\\;");
}

/// Tests formatting a command into wire argv tokens with trailing semicolon escapes.
#[test]
fn test_command_wire_args_formatting() {
    let cmd = Command::with_args("run-shell", &["echo 1;", "simple"]).unwrap();
    let wire = cmd.wire_args();
    assert_eq!(wire, vec!["run-shell", r"echo 1\;", "simple"]);
}

/// Tests control line quoting: printable text stays readable, while bytes tmux would
/// interpret inside double quotes are octal-escaped.
#[test]
fn test_command_to_control_line_quoting() {
    let cmd = Command::with_args("send-keys", &["-t", "0", "hello world"]).unwrap();
    let line = cmd.to_control_line().unwrap();
    assert_eq!(line, r#"send-keys -t 0 "hello world""#);

    let quoted_semi = Command::with_args("display-message", &["status;done"]).unwrap();
    let semi_line = quoted_semi.to_control_line().unwrap();
    assert!(semi_line.starts_with("display-message "));
    assert!(semi_line.contains(r#""status;done""#));

    let expanding = Command::with_args("display-message", &["~/$HOME `x` \"q\" \\"]).unwrap();
    assert_eq!(
        expanding.to_control_line().unwrap(),
        r#"display-message "\176/\044HOME \140x\140 \042q\042 \134""#
    );

    let clean = Command::with_args("list-windows", &["-a"]).unwrap();
    assert_eq!(clean.to_control_line().unwrap(), "list-windows -a");
}

/// Tests constructing a `CommandSequence`, verifying length, immutability, and wire args flattening.
#[test]
fn test_command_sequence_construction_and_flattening() {
    let cmd1 = Command::with_args("new-session", &["-d", "-s", "dev"]).unwrap();
    let cmd2 = Command::with_args("split-window", &["-h"]).unwrap();
    let cmd3 = Command::with_args("select-pane", &["-t", "0"]).unwrap();

    let seq = CommandSequence::new(vec![cmd1, cmd2, cmd3]);
    assert_eq!(seq.len(), 3);
    assert!(!seq.is_empty());
    assert_eq!(seq.commands()[0].name(), "new-session");
    assert_eq!(seq.commands()[1].name(), "split-window");
    assert_eq!(seq.commands()[2].name(), "select-pane");

    let wire = seq.to_wire_args();
    assert_eq!(
        wire,
        vec![
            "new-session",
            "-d",
            "-s",
            "dev",
            ";",
            "split-window",
            "-h",
            ";",
            "select-pane",
            "-t",
            "0",
        ]
    );
}

/// Tests that an empty `CommandSequence` has zero length, `is_empty` true, and empty wire args.
#[test]
fn test_command_sequence_empty() {
    let seq = CommandSequence::default();
    assert!(seq.is_empty());
    assert_eq!(seq.len(), 0);
    assert!(seq.commands().is_empty());
    assert!(seq.to_wire_args().is_empty());

    let explicit_empty = CommandSequence::new(Vec::new());
    assert!(explicit_empty.is_empty());
    assert_eq!(explicit_empty.len(), 0);
}

/// Tests parsing a standard semicolon-separated compound command sequence.
#[test]
fn test_parse_sequence_standard() {
    let raw = "set-option -g status on ; display-message -p 'ready'";
    let seq = parse_sequence(raw).unwrap();
    assert_eq!(seq.len(), 2);

    let cmd0 = &seq.commands()[0];
    assert_eq!(cmd0.name(), "set-option");
    assert_eq!(cmd0.args(), &["-g", "status", "on"]);

    let cmd1 = &seq.commands()[1];
    assert_eq!(cmd1.name(), "display-message");
    assert_eq!(cmd1.args(), &["-p", "ready"]);
}

/// Tests that semicolons inside quotes do not split a command sequence.
#[test]
fn test_parse_sequence_quoted_semicolons() {
    let raw = r#"send-keys "echo 'hello; world'" ; display-message "done; finished""#;
    let seq = parse_sequence(raw).unwrap();
    assert_eq!(seq.len(), 2);

    assert_eq!(seq.commands()[0].name(), "send-keys");
    assert_eq!(seq.commands()[0].args(), &["echo 'hello; world'"]);

    assert_eq!(seq.commands()[1].name(), "display-message");
    assert_eq!(seq.commands()[1].args(), &["done; finished"]);
}

/// Tests that escaped semicolons inside sequence text are literal arguments, as in tmux.
#[test]
fn test_parse_sequence_escaped_semicolons() {
    let raw = r"new-session -d \; split-window -h";
    let seq = parse_sequence(raw).unwrap();
    assert_eq!(seq.len(), 1);
    assert_eq!(seq.commands()[0].name(), "new-session");
    assert_eq!(seq.commands()[0].args(), &["-d", ";", "split-window", "-h"]);
}

/// Tests that syntax errors in compound sequences (unterminated quotes, braces, newlines, empty tokens) fail.
#[test]
fn test_parse_sequence_syntax_errors() {
    assert!(parse_sequence(r#""unterminated quote ; split-window"#).is_err());
    assert!(parse_sequence("{display}").is_err());
    assert!(parse_sequence("x\ny").is_err());
    assert!(parse_sequence("x ; ; y").is_err());
}

#[test]
fn parsed_command_text_rejects_tmux_expansion() {
    for text in [
        "display-message $HOME",
        "display-message a$HOME",
        "display-message ${HOME}",
        "display-message \"$HOME\"",
        "display-message \"a $_x\"",
        "display-message ~",
        "display-message ~/x",
        "display-message \"~/x\"",
        "display-message a\"~\"",
    ] {
        assert!(parse_sequence(text).is_err(), "accepted {text:?}");
    }

    for (text, expected) in [
        ("display-message '$HOME'", "$HOME"),
        (r"display-message \$HOME", "$HOME"),
        ("display-message '~/x'", "~/x"),
        ("display-message a~", "a~"),
        ("display-message \"a~\"", "a~"),
        ("display-message $0", "$0"),
    ] {
        let parsed = parse_sequence(text).unwrap();
        assert_eq!(parsed.commands()[0].args(), &[expected], "{text:?}");
    }
}

/// Tests parsing a standard command line with socket path, config file, and subcommands.
#[test]
fn test_parse_command_line_standard() {
    let args = to_args(&[
        "-S",
        "/tmp/custom.sock",
        "-f",
        "/etc/tmux.conf",
        "new-session",
        "-d",
        "-s",
        "my-session",
    ]);
    let parsed: ParsedCommandLine = parse_command_line(&args).unwrap();

    assert_eq!(
        parsed.config.socket,
        Some(Socket::Path(PathBuf::from("/tmp/custom.sock")))
    );
    assert_eq!(
        parsed.config.config_file.as_deref(),
        Some(Path::new("/etc/tmux.conf"))
    );
    assert_eq!(parsed.action, RootActionKind::Command);

    let cmd = parsed.single_command().unwrap();
    assert_eq!(cmd.name(), "new-session");
    assert_eq!(cmd.args(), &["-d", "-s", "my-session"]);
}

/// Tests parsing an attached socket name without space between flag and argument.
#[test]
fn test_parse_command_line_attached_socket_name() {
    let args = to_args(&["-Lwork", "list-panes"]);
    let parsed = parse_command_line(&args).unwrap();

    assert_eq!(parsed.config.socket, Some(Socket::Name("work".to_string())));
    assert_eq!(parsed.action, RootActionKind::Command);

    let cmd = parsed.single_command().unwrap();
    assert_eq!(cmd.name(), "list-panes");
    assert!(cmd.args().is_empty());
}

/// Tests parsing root flags only without any subcommands.
#[test]
fn test_parse_command_line_flags_only() {
    let args = to_args(&["-u", "-v"]);
    let parsed = parse_command_line(&args).unwrap();

    assert_eq!(parsed.action, RootActionKind::Default);
    assert_eq!(parsed.config.utf8, Utf8Mode::Force);
    assert_eq!(parsed.config.log_level, LogLevel::Verbose);
    assert!(parsed.single_command().is_none());
}

/// Tests parsing the shell command flag (-c) and foreground daemon execution flag (-D).
#[test]
fn test_parse_command_line_shell_and_foreground() {
    let shell_args = to_args(&["-c", "echo hello"]);
    let parsed_shell = parse_command_line(&shell_args).unwrap();
    assert_eq!(parsed_shell.action, RootActionKind::Shell);
    assert_eq!(parsed_shell.shell_command.as_deref(), Some("echo hello"));

    let fg_args = to_args(&["-D"]);
    let parsed_fg = parse_command_line(&fg_args).unwrap();
    assert_eq!(parsed_fg.action, RootActionKind::Foreground);
}

/// Tests help (-h) and version (-V) flag parsing and their precedence over control mode.
#[test]
fn test_parse_command_line_help_and_version_precedence() {
    let parsed_h = parse_command_line(&to_args(&["-h"])).unwrap();
    assert_eq!(parsed_h.action, RootActionKind::Help);

    let parsed_v = parse_command_line(&to_args(&["-V"])).unwrap();
    assert_eq!(parsed_v.action, RootActionKind::Version);

    let parsed_ch = parse_command_line(&to_args(&["-C", "-h"])).unwrap();
    assert_eq!(parsed_ch.action, RootActionKind::Help);

    let parsed_cv = parse_command_line(&to_args(&["-C", "-V"])).unwrap();
    assert_eq!(parsed_cv.action, RootActionKind::Version);
}

/// Tests bundled root flags (-2ulvvN) and verbosity counting.
#[test]
fn test_parse_command_line_bundled_flags() {
    let args = to_args(&["-2ulvvN"]);
    let parsed = parse_command_line(&args).unwrap();

    assert!(parsed.config.colors_256);
    assert_eq!(parsed.config.utf8, Utf8Mode::Force);
    assert!(parsed.config.login_shell);
    assert_eq!(parsed.config.log_level, LogLevel::Debug);
    assert_eq!(parsed.start_policy, StartPolicy::ExistingOnly);

    let single_v = to_args(&["-v"]);
    let parsed_v = parse_command_line(&single_v).unwrap();
    assert_eq!(parsed_v.config.log_level, LogLevel::Verbose);
}

/// Tests that the double-dash delimiter stops flag parsing and treats remaining tokens as commands.
#[test]
fn test_parse_command_line_double_dash_delimiter() {
    let args = to_args(&["-u", "--", "list-panes", "-a"]);
    let parsed = parse_command_line(&args).unwrap();

    assert_eq!(parsed.config.utf8, Utf8Mode::Force);
    assert_eq!(parsed.action, RootActionKind::Command);
    let cmd = parsed.single_command().unwrap();
    assert_eq!(cmd.name(), "list-panes");
    assert_eq!(cmd.args(), &["-a"]);
}

/// Tests parsing client terminal feature overrides via the -T flag.
#[test]
fn test_parse_command_line_terminal_features() {
    let args = to_args(&["-T", "256,RGB", "list-windows"]);
    let parsed = parse_command_line(&args).unwrap();

    assert_eq!(
        parsed.config.terminal_features,
        vec!["256".to_string(), "RGB".to_string()]
    );
    let cmd = parsed.single_command().unwrap();
    assert_eq!(cmd.name(), "list-windows");
}

/// Tests parsing control mode flags (-C and -CC) and control echo suppression.
#[test]
fn test_parse_command_line_control_modes() {
    let parsed_c = parse_command_line(&to_args(&["-C"])).unwrap();
    assert_eq!(parsed_c.action, RootActionKind::Control);
    assert!(!parsed_c.control_no_echo);

    let parsed_cc = parse_command_line(&to_args(&["-CC"])).unwrap();
    assert_eq!(parsed_cc.action, RootActionKind::Control);
    assert!(parsed_cc.control_no_echo);
}

/// Tests parsing multiple commands separated by semicolons in command-line arguments.
#[test]
fn test_parse_command_line_command_sequence_tokens() {
    let args = to_args(&["new-session", "-d", ";", "split-window", "-h"]);
    let parsed = parse_command_line(&args).unwrap();

    assert_eq!(parsed.action, RootActionKind::Command);
    assert_eq!(parsed.commands.len(), 2);
    assert_eq!(parsed.commands.commands()[0].name(), "new-session");
    assert_eq!(parsed.commands.commands()[0].args(), &["-d"]);
    assert_eq!(parsed.commands.commands()[1].name(), "split-window");
    assert_eq!(parsed.commands.commands()[1].args(), &["-h"]);

    // tmux reads a trailing `\;` in argv as a literal semicolon, not a separator.
    let escaped = to_args(&["new-session", "-d", r"\;", "split-window", "-h"]);
    let parsed_escaped = parse_command_line(&escaped).unwrap();
    assert_eq!(parsed_escaped.commands.len(), 1);
    assert_eq!(
        parsed_escaped.commands.commands()[0].args(),
        &["-d", ";", "split-window", "-h"]
    );

    let attached = to_args(&["new-session", "-d;", "split-window", "-h"]);
    let parsed_attached = parse_command_line(&attached).unwrap();
    assert_eq!(parsed_attached.commands.len(), 2);
    assert_eq!(parsed_attached.commands.commands()[0].args(), &["-d"]);
}

/// Tests error handling on unknown flags, missing arguments, empty flag values, and invalid command lines.
#[test]
fn test_parse_command_line_errors() {
    assert!(parse_command_line(&to_args(&["-X"])).is_err());
    assert!(parse_command_line(&to_args(&["--help"])).is_err());
    assert!(parse_command_line(&to_args(&["-S"])).is_err());
    assert!(parse_command_line(&to_args(&["-L", ""])).is_err());
    assert!(parse_command_line(&to_args(&["-S", ""])).is_err());
    assert!(parse_command_line(&to_args(&["-c"])).is_err());
    assert!(parse_command_line(&to_args(&["-T"])).is_err());
    assert!(parse_command_line(&to_args(&[";"])).is_err());
    assert!(parse_command_line(&to_args(&[";", ";"])).is_err());
}
