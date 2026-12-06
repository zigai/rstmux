//! Integration and unit tests for program launchers, environment wrappers,
//! exact argument preservation, and process runner execution limits.

use rstmux::create::{NewWindowOptions, Program, build_program_args};
use rstmux::error::Error;
use rstmux::testing::TmuxTestServer;
use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command as StdCommand, Stdio};
use std::thread::sleep;
use std::time::Duration;

fn text_args(args: &[rstmux::CommandArg]) -> Result<Vec<String>, &'static str> {
    return args
        .iter()
        .map(|arg| {
            return arg
                .as_os_str()
                .to_str()
                .map(str::to_string)
                .ok_or("argument is not UTF-8");
        })
        .collect();
}

/// Verifies that `Program::Default` produces an empty argv slice, invoking tmux's default shell.
#[test]
fn test_program_default_argv() {
    let prog = Program::Default;
    let argv = prog.argv().unwrap();
    assert!(argv.is_empty(), "Program::Default argv should be empty");
}

/// Verifies that `Program::exec` with arguments produces the exact command and arguments.
#[test]
fn test_program_exec_with_args_argv() {
    let prog = Program::exec_with_args("/bin/echo", &["hello", "world"]);
    let argv = prog.argv().unwrap();
    assert_eq!(argv, vec!["/bin/echo", "hello", "world"]);
}

/// Argument setters append literal arguments without losing existing or empty values.
#[test]
fn test_program_argument_setters_preserve_arguments() {
    let program = Program::exec_with_args("/bin/echo", &["first"])
        .arg("two words")
        .unwrap()
        .args(&["", "$HOME", ";"])
        .unwrap();
    assert_eq!(
        program.argv().unwrap(),
        vec!["/bin/echo", "first", "two words", "", "$HOME", ";"]
    );
}

/// Non-exec programs reject arguments instead of silently discarding them.
#[test]
fn test_program_argument_setters_reject_non_exec() {
    for program in [Program::Default, Program::shell("echo")] {
        assert!(matches!(
            program.clone().arg("hello"),
            Err(Error::InvalidArgument(_))
        ));
        assert!(matches!(
            program.args(&["hello", "world"]),
            Err(Error::InvalidArgument(_))
        ));
    }
}

/// Verifies that `Program::exec` without arguments wraps into a shell execution
/// (`/bin/sh -c 'exec "$@"' rstmux-exec <command>`) so tmux does not split command strings.
#[test]
fn test_program_exec_zero_args_wrapper() {
    let prog = Program::exec("/bin/echo");
    let argv = prog.argv().unwrap();
    assert_eq!(argv.len(), 5);
    assert_eq!(argv[0], "/bin/sh");
    assert_eq!(argv[1], "-c");
    assert_eq!(argv[2], r#"exec "$@""#);
    assert_eq!(argv[3], "rstmux-exec");
    assert_eq!(argv[4], "/bin/echo");
}

/// Verifies that a zero-argument command starting with a leading dash and no path separator
/// is rejected as `Unsupported` because tmux would interpret it as a flag.
#[test]
fn test_program_exec_leading_dash_without_path() {
    let prog = Program::exec("-mycmd");
    let err = prog.argv().unwrap_err();
    assert!(
        matches!(err, Error::Unsupported(_)),
        "leading dash without slash should be rejected"
    );
}

/// Verifies that a zero-argument command starting with a leading dash but with a path prefix
/// (`./-mycmd`) is accepted.
#[test]
fn test_program_exec_leading_dash_with_slash() {
    let prog = Program::exec("./-mycmd");
    let argv = prog.argv().unwrap();
    assert_eq!(argv.len(), 5);
    assert_eq!(argv[4], "./-mycmd");
}

/// Verifies that empty executables and arguments containing embedded NUL bytes are rejected
/// as `InvalidArgument` errors.
#[test]
fn test_program_exec_validation_empty_and_nul() {
    let prog_empty = Program::exec("");
    assert!(matches!(
        prog_empty.argv().unwrap_err(),
        Error::InvalidArgument(_)
    ));

    let prog_nul_cmd = Program::exec("/bin/echo\0");
    assert!(matches!(
        prog_nul_cmd.argv().unwrap_err(),
        Error::InvalidArgument(_)
    ));

    let prog_nul_arg = Program::exec_with_args("/bin/echo", &["arg\0bad"]);
    assert!(matches!(
        prog_nul_arg.argv().unwrap_err(),
        Error::InvalidArgument(_)
    ));
}

/// Verifies that `Program::shell` passes scripts verbatim and rejects embedded NUL bytes.
#[test]
fn test_program_shell_argv_and_nul_validation() {
    let prog = Program::shell("echo 'hello shell'");
    let argv = prog.argv().unwrap();
    assert_eq!(argv, vec!["echo 'hello shell'"]);

    let prog_nul = Program::shell("echo\0bad");
    assert!(matches!(
        prog_nul.argv().unwrap_err(),
        Error::InvalidArgument(_)
    ));
}

/// Verifies that `build_program_args` formats working directory into `-c <path>`.
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates argument conversion errors"
)]
#[test]
fn test_build_program_args_directory() -> Result<(), &'static str> {
    let args = build_program_args(Some(Path::new("/tmp")), None, None, None).unwrap();
    assert_eq!(text_args(&args)?, ["-c", "/tmp"]);
    return Ok(());
}

/// Verifies that a working directory containing an embedded NUL byte is rejected.
#[test]
fn test_build_program_args_directory_nul_rejected() {
    let err = build_program_args(Some(Path::new("/tmp\0bad")), None, None, None).unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Verifies that `build_program_args` formats native tmux environment variables
/// into sorted `-e KEY=VAL` flags.
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates argument conversion errors"
)]
#[test]
fn test_build_program_args_tmux_env() -> Result<(), &'static str> {
    let mut tenv = HashMap::new();
    tenv.insert("KEY_B".to_string(), "val_b".to_string());
    tenv.insert("KEY_A".to_string(), "val_a".to_string());

    let args = build_program_args(None, None, Some(&tenv), None).unwrap();
    assert_eq!(
        text_args(&args)?,
        ["-e", "KEY_A=val_a", "-e", "KEY_B=val_b"]
    );
    return Ok(());
}

/// Verifies that tmux environment keys containing `=` or NUL bytes are rejected.
#[test]
fn test_build_program_args_tmux_env_invalid_key() {
    let mut tenv = HashMap::new();
    tenv.insert("INVALID=KEY".to_string(), "val".to_string());

    let err = build_program_args(None, None, Some(&tenv), None).unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Verifies that `build_program_args` wraps execution in a shell environment exporter
/// when custom environment variables are provided.
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates argument conversion errors"
)]
#[test]
fn test_build_program_args_env_wrapper() -> Result<(), &'static str> {
    let mut env = HashMap::new();
    env.insert("FOO".to_string(), "bar".to_string());

    let prog = Program::exec_with_args("/bin/echo", &["hi"]);

    let args = build_program_args(None, Some(&env), None, Some(&prog)).unwrap();
    let args = text_args(&args)?;
    assert_eq!(args[0], "/bin/sh");
    assert_eq!(args[1], "-c");
    assert!(args[2].contains("export"));
    assert_eq!(args[3], "rstmux-env");
    assert_eq!(args[4], "FOO=bar");
    assert_eq!(args[5], "--");
    assert_eq!(args[6], "/bin/echo");
    assert_eq!(args[7], "hi");
    return Ok(());
}

/// Caller-chosen variable names, including names the launcher scripts used internally in
/// earlier versions, reach the program unchanged and cannot corrupt argument handling.
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates argument conversion errors"
)]
#[test]
fn test_env_wrapper_names_do_not_collide_with_launcher() -> Result<(), &'static str> {
    let mut env = HashMap::new();
    for (key, value) in [
        ("n", "5"),
        ("s", "script"),
        ("tmux_shell", "x"),
        ("A", "a b"),
    ] {
        env.insert(key.to_string(), value.to_string());
    }

    let cases = [
        (
            Program::exec_with_args(
                "/bin/sh",
                &[
                    "-c",
                    r#"printf '%s|' "$n" "$s" "$tmux_shell" "$A" "$0""#,
                    "arg0",
                ],
            ),
            "5|script|x|a b|arg0|",
        ),
        (
            Program::shell(r#"printf '%s|' "$n" "$s" "$tmux_shell" "$A""#),
            "5|script|x|a b|",
        ),
        (Program::exec("/usr/bin/env"), ""),
    ];
    for (program, expected) in cases {
        let argv = build_program_args(None, Some(&env), None, Some(&program)).unwrap();
        let argv = text_args(&argv)?;
        let output = StdCommand::new(&argv[0])
            .args(&argv[1..])
            .env("SHELL", "/bin/sh")
            .output()
            .unwrap();
        assert!(output.status.success(), "{argv:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();

        if expected.is_empty() {
            assert!(stdout.lines().any(|line| return line == "n=5"), "{stdout}");
            assert!(
                stdout.lines().any(|line| return line == "A=a b"),
                "{stdout}"
            );
        } else {
            assert_eq!(stdout, expected);
        }
    }

    let mut invalid = HashMap::new();
    invalid.insert("1BAD".to_string(), "x".to_string());

    let program = Program::exec("/bin/true");
    assert!(matches!(
        build_program_args(None, Some(&invalid), None, Some(&program)),
        Err(Error::InvalidArgument(_))
    ));
    return Ok(());
}

/// Verifies that passing environment overrides without an explicit `Exec` or `Shell` program
/// is rejected as `Unsupported`.
#[test]
fn test_build_program_args_env_rejects_default_or_none() {
    let mut env = HashMap::new();
    env.insert("A".to_string(), "b".to_string());

    let err1 = build_program_args(None, Some(&env), None, Some(&Program::Default)).unwrap_err();
    assert!(matches!(err1, Error::Unsupported(_)));

    let err2 = build_program_args(None, Some(&env), None, None).unwrap_err();
    assert!(matches!(err2, Error::Unsupported(_)));
}

/// Tests exact positional argument preservation through an external executable fixture,
/// ensuring special characters, spaces, quotes, and tmux syntax are not mangled.
#[test]
fn test_program_exec_exact_argv_preservation() {
    let temp_dir = tempfile::tempdir().unwrap();
    let script_path = temp_dir.path().join("fixture_args.sh");

    // Script that prints argc and null-delimited arguments
    let script =
        "#!/bin/sh\nprintf '%s\\0' \"$#\"\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done\n";
    fs::write(&script_path, script).unwrap();
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    wait_until_executable(&script_path).unwrap();

    let test_cases: Vec<Vec<&str>> = vec![
        vec![],
        vec![""],
        vec![
            "simple",
            "has space",
            "dollar$var",
            "semi;colon",
            "single'quote",
            "double\"quote",
            "#{pane_id}",
        ],
    ];

    for args in test_cases {
        let prog = Program::exec_with_args(script_path.to_str().unwrap(), &args);
        let argv = prog.argv().unwrap();

        let output = StdCommand::new(&argv[0]).args(&argv[1..]).output().unwrap();

        assert!(output.status.success());
        let stdout_str = String::from_utf8(output.stdout).unwrap();
        let parts: Vec<&str> = stdout_str.split('\0').collect();

        assert_eq!(parts[0], args.len().to_string(), "argc mismatch");

        for (i, expected_arg) in args.iter().enumerate() {
            assert_eq!(parts.get(i + 1).copied(), Some(*expected_arg));
        }
    }
}

/// Verifies that the environment wrapper script correctly exports variables before launching
/// an executed binary.
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates argument conversion errors"
)]
#[test]
fn test_environment_launcher_script_execution() -> Result<(), &'static str> {
    let mut env = HashMap::new();
    env.insert("CUSTOM_VAR".to_string(), "custom_val_123".to_string());
    env.insert("SPACE_VAR".to_string(), "hello world".to_string());

    let prog = Program::exec_with_args(
        "/bin/sh",
        &["-c", r#"printf '%s|%s' "$CUSTOM_VAR" "$SPACE_VAR""#],
    );

    let args = build_program_args(None, Some(&env), None, Some(&prog)).unwrap();
    let args = text_args(&args)?;

    let output = StdCommand::new(&args[0]).args(&args[1..]).output().unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout, "custom_val_123|hello world");
    return Ok(());
}

/// Verifies that the environment wrapper script correctly exports variables for a shell program.
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures; Result propagates argument conversion errors"
)]
#[test]
fn test_shell_environment_launcher_execution() -> Result<(), &'static str> {
    let mut env = HashMap::new();
    env.insert("SHELL_VAR".to_string(), "shell_value_xyz".to_string());

    let prog = Program::shell(r#"printf '%s' "$SHELL_VAR""#);
    let args = build_program_args(None, Some(&env), None, Some(&prog)).unwrap();
    let args = text_args(&args)?;

    let output = StdCommand::new(&args[0]).args(&args[1..]).output().unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout, "shell_value_xyz");
    return Ok(());
}

/// Integration test verifying that creating windows with `Program::exec` and `Program::shell`
/// launches the expected processes in an isolated tmux server daemon.
#[test]
fn test_integration_new_window_with_program() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let exec_win = sess
        .new_window(
            NewWindowOptions::default()
                .name("exec-win")
                .program(Program::exec_with_args("/bin/sh", &["-c", "sleep 60"])),
        )
        .unwrap();

    assert_eq!(exec_win.window().unwrap().name().unwrap(), "exec-win");

    let shell_win = sess
        .new_window(
            NewWindowOptions::default()
                .name("shell-win")
                .program(Program::shell("sleep 60")),
        )
        .unwrap();

    assert_eq!(shell_win.window().unwrap().name().unwrap(), "shell-win");
}

// Another test thread can fork while this thread still holds the script open for writing;
// the forked child keeps that descriptor until it execs, and running the script meanwhile
// fails with ETXTBSY. Wait until one exec succeeds before handing the script out.
fn wait_until_executable(path: &Path) -> io::Result<()> {
    for _ in 0..200 {
        match StdCommand::new(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                // The child may have exited before the kill; wait still reaps it.
                drop(child.kill());
                child.wait()?;
                return Ok(());
            }
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy => {
                sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error),
        }
    }
    return Err(io::Error::new(
        ErrorKind::ExecutableFileBusy,
        "fixture script stayed busy",
    ));
}
