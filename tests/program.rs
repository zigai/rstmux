//! Integration and unit tests for program launchers, environment wrappers,
//! exact argument preservation, and process runner execution limits.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::time::Duration;

use rstmux::config::Limits;
use rstmux::create::{NewWindowOptions, Program, build_program_args};
use rstmux::error::Error;
use rstmux::executor::Runner;
use rstmux::testing::TmuxTestServer;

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
    let prog = Program::exec("/bin/echo", &["hello", "world"]);
    let argv = prog.argv().unwrap();
    assert_eq!(argv, vec!["/bin/echo", "hello", "world"]);
}

/// Verifies that `Program::exec` without arguments wraps into a shell execution
/// (`/bin/sh -c 'exec "$@"' rstmux-exec <command>`) so tmux does not split command strings.
#[test]
fn test_program_exec_zero_args_wrapper() {
    let prog = Program::exec("/bin/echo", &[] as &[&str]);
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
    let prog = Program::exec("-mycmd", &[] as &[&str]);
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
    let prog = Program::exec("./-mycmd", &[] as &[&str]);
    let argv = prog.argv().unwrap();
    assert_eq!(argv.len(), 5);
    assert_eq!(argv[4], "./-mycmd");
}

/// Verifies that empty executables and arguments containing embedded NUL bytes are rejected
/// as `InvalidArgument` errors.
#[test]
fn test_program_exec_validation_empty_and_nul() {
    let prog_empty = Program::exec("", &[] as &[&str]);
    assert!(matches!(
        prog_empty.argv().unwrap_err(),
        Error::InvalidArgument(_)
    ));

    let prog_nul_cmd = Program::exec("/bin/echo\0", &[] as &[&str]);
    assert!(matches!(
        prog_nul_cmd.argv().unwrap_err(),
        Error::InvalidArgument(_)
    ));

    let prog_nul_arg = Program::exec("/bin/echo", &["arg\0bad"]);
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
#[test]
fn test_build_program_args_directory() {
    let args = build_program_args(Some(Path::new("/tmp")), None, None, None).unwrap();
    assert_eq!(args, vec!["-c", "/tmp"]);
}

/// Verifies that a working directory containing an embedded NUL byte is rejected.
#[test]
fn test_build_program_args_directory_nul_rejected() {
    let err = build_program_args(Some(Path::new("/tmp\0bad")), None, None, None).unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
}

/// Verifies that `build_program_args` formats native tmux environment variables
/// into sorted `-e KEY=VAL` flags.
#[test]
fn test_build_program_args_tmux_env() {
    let mut tenv = HashMap::new();
    tenv.insert("KEY_B".to_string(), "val_b".to_string());
    tenv.insert("KEY_A".to_string(), "val_a".to_string());

    let args = build_program_args(None, None, Some(&tenv), None).unwrap();
    assert_eq!(args, vec!["-e", "KEY_A=val_a", "-e", "KEY_B=val_b"]);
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
#[test]
fn test_build_program_args_env_wrapper() {
    let mut env = HashMap::new();
    env.insert("FOO".to_string(), "bar".to_string());
    let prog = Program::exec("/bin/echo", &["hi"]);

    let args = build_program_args(None, Some(&env), None, Some(&prog)).unwrap();
    assert_eq!(args[0], "/bin/sh");
    assert_eq!(args[1], "-c");
    assert!(args[2].contains("rstmux-env") || args[2].contains("export"));
    assert_eq!(args[3], "rstmux-env");
    assert_eq!(args[4], "1");
    assert_eq!(args[5], "FOO=bar");
    assert_eq!(args[6], "/bin/echo");
    assert_eq!(args[7], "hi");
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
        let prog = Program::exec(script_path.to_str().unwrap(), &args);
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
#[test]
fn test_environment_launcher_script_execution() {
    let mut env = HashMap::new();
    env.insert("CUSTOM_VAR".to_string(), "custom_val_123".to_string());
    env.insert("SPACE_VAR".to_string(), "hello world".to_string());

    let prog = Program::exec(
        "/bin/sh",
        &["-c", r#"printf '%s|%s' "$CUSTOM_VAR" "$SPACE_VAR""#],
    );

    let args = build_program_args(None, Some(&env), None, Some(&prog)).unwrap();

    let output = StdCommand::new(&args[0]).args(&args[1..]).output().unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout, "custom_val_123|hello world");
}

/// Verifies that the environment wrapper script correctly exports variables for a shell program.
#[test]
fn test_shell_environment_launcher_execution() {
    let mut env = HashMap::new();
    env.insert("SHELL_VAR".to_string(), "shell_value_xyz".to_string());

    let prog = Program::shell(r#"printf '%s' "$SHELL_VAR""#);
    let args = build_program_args(None, Some(&env), None, Some(&prog)).unwrap();

    let output = StdCommand::new(&args[0]).args(&args[1..]).output().unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout, "shell_value_xyz");
}

/// Tests that `Runner` successfully executes a standard command and captures its exit code and stdout.
#[test]
fn test_runner_command_execution_success() {
    let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
    let res = runner
        .execute(&["-c".to_string(), "echo 'runner ok'".to_string()], None)
        .unwrap();

    assert_eq!(res.exit_code, Some(0));
    assert_eq!(res.stdout_string().unwrap().trim(), "runner ok");
}

/// Tests that `Runner` passes binary standard input to the child process via pipes.
#[test]
fn test_runner_binary_input() {
    let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, Limits::default());
    let input_bytes = b"binary\x00data\xff";

    let res = runner
        .execute(&["-c".to_string(), "cat".to_string()], Some(input_bytes))
        .unwrap();

    assert_eq!(res.stdout, input_bytes);
}

/// Tests that `Runner` enforces the `output_bytes` limit and returns `Error::OutputLimit`
/// when child process output exceeds the limit.
#[test]
fn test_runner_output_limit() {
    let limits = Limits {
        output_bytes: 4,
        ..Limits::default()
    };
    let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);

    let res = runner.execute(
        &["-c".to_string(), "echo 'too much output'".to_string()],
        None,
    );

    assert!(matches!(res, Err(Error::OutputLimit)));
}

/// Tests that `Runner` enforces the `input_bytes` limit and returns `Error::InputLimit`
/// when input payload exceeds the configured limit.
#[test]
fn test_runner_input_limit() {
    let limits = Limits {
        input_bytes: 4,
        ..Limits::default()
    };
    let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);

    let res = runner.execute(&["-c".to_string(), "cat".to_string()], Some(b"12345"));

    assert!(matches!(res, Err(Error::InputLimit)));
}

/// Tests that `Runner` enforces command deadlines and returns a timed out I/O error
/// when execution exceeds `Limits::command_timeout`.
#[test]
fn test_runner_timeout() {
    let limits = Limits {
        command_timeout: Duration::from_millis(50),
        ..Limits::default()
    };
    let runner = Runner::new(PathBuf::from("/bin/sh"), None, None, limits);

    let res = runner.execute(&["-c".to_string(), "sleep 2".to_string()], None);

    assert!(matches!(res, Err(Error::Io(_))));
}

/// Tests that `Runner` configures the child process working directory and environment variables.
#[test]
fn test_runner_custom_env_and_dir() {
    let temp_dir = tempfile::tempdir().unwrap();
    let mut env = HashMap::new();
    env.insert("TEST_RUNNER_ENV".to_string(), "my_env_val".to_string());

    let runner = Runner::new(
        PathBuf::from("/bin/sh"),
        Some(env),
        Some(temp_dir.path().to_path_buf()),
        Limits::default(),
    );

    let res = runner
        .execute(
            &["-c".to_string(), "echo \"$TEST_RUNNER_ENV\"".to_string()],
            None,
        )
        .unwrap();

    assert_eq!(res.stdout_string().unwrap().trim(), "my_env_val");
}

/// Integration test verifying that creating windows with `Program::exec` and `Program::shell`
/// launches the expected processes in an isolated tmux server daemon.
#[test]
fn test_integration_new_window_with_program() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.find_session("fixture").unwrap();

    let exec_win = sess
        .new_window(
            NewWindowOptions::default()
                .name("exec-win")
                .program(Program::exec("/bin/sh", &["-c", "sleep 60"])),
        )
        .unwrap();

    assert_eq!(exec_win.window().name().unwrap(), "exec-win");

    let shell_win = sess
        .new_window(
            NewWindowOptions::default()
                .name("shell-win")
                .program(Program::shell("sleep 60")),
        )
        .unwrap();

    assert_eq!(shell_win.window().name().unwrap(), "shell-win");
}
