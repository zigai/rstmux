//! Process configuration, deadlines, and operational error propagation.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{Permissions, set_permissions, write};
use std::io::{self, ErrorKind};
use std::num::ParseIntError;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use tempfile::{TempDir, tempdir};

use rstmux::testing::TmuxTestServer;
use rstmux::{
    AttachOptions, Command, Config, Error, Limits, Result, Server, ServerIdentity, SessionId,
};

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

fn scripted_server(script: &str, limits: Limits) -> Result<(TempDir, Server)> {
    let directory = tempdir().map_err(Error::Io)?;
    let binary = directory.path().join("tmux-test");
    write(&binary, format!("#!/bin/sh\n{script}\n")).map_err(Error::Io)?;
    set_permissions(&binary, Permissions::from_mode(0o700)).map_err(Error::Io)?;
    wait_until_executable(&binary).map_err(Error::Io)?;
    let server = Server::new(Config {
        binary,
        env: Some(HashMap::from([(
            "RSTMUX_PROCESS_TEST".into(),
            "preserved".into(),
        )])),
        dir: Some(directory.path().to_path_buf()),
        limits,
        ..Config::default()
    })?;
    return Ok((directory, server));
}

#[test]
fn native_socket_config_and_command_paths_reach_the_process() {
    let (directory, _) = scripted_server("exit 0", Limits::default()).unwrap();
    let binary = directory.path().join("argv-probe");
    write(&binary, b"#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
    set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
    wait_until_executable(&binary).unwrap();

    let socket = directory
        .path()
        .join(OsString::from_vec(b"sock,\xff".to_vec()));
    let config_file = directory
        .path()
        .join(OsString::from_vec(b"conf,\xfe".to_vec()));
    let path = PathBuf::from(OsString::from_vec(b"file,\xfd".to_vec()));
    let server = Server::new(
        Config::new()
            .binary(binary)
            .socket_path(&socket)
            .config_file(&config_file)
            .env(HashMap::new()),
    )
    .unwrap();
    let mut command = Command::new("source-file").unwrap();
    command.arg_path(&path).unwrap();
    let output = server.run(&command).unwrap();
    let lines: Vec<_> = output.stdout.split(|byte| return *byte == b'\n').collect();
    assert!(lines.contains(&socket.as_os_str().as_bytes()));
    assert!(lines.contains(&config_file.as_os_str().as_bytes()));
    assert!(lines.contains(&path.as_os_str().as_bytes()));
}

#[test]
fn explicit_environment_controls_binary_resolution() {
    let (directory, _) = scripted_server("exit 0", Limits::default()).unwrap();
    let missing = Server::new(Config::new().binary("tmux").env(HashMap::new())).unwrap_err();
    assert!(matches!(&missing, Error::Io(error) if error.kind() == ErrorKind::NotFound));
    let binary = directory.path().join("selected");
    write(&binary, b"#!/bin/sh\nprintf chosen").unwrap();
    set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
    wait_until_executable(&binary).unwrap();

    let environment = HashMap::from([("PATH".into(), directory.path().as_os_str().to_owned())]);
    let server = Server::new(Config::new().binary("selected").env(environment)).unwrap();
    assert_eq!(
        server
            .run(&Command::new("display-message").unwrap())
            .unwrap()
            .stdout,
        b"chosen"
    );
    set_permissions(&binary, Permissions::from_mode(0o600)).unwrap();
    let error = Server::new(Config::new().binary(&binary).env(HashMap::new())).unwrap_err();
    assert!(matches!(&error, Error::Io(error) if error.kind() == ErrorKind::PermissionDenied));
}

#[test]
fn daemon_version_requires_numeric_support_or_openbsd_evidence() {
    for (version, evidence, supported) in [
        ("3.6", "1", false),
        ("3.7", "", true),
        ("openbsd-7.8", "", false),
        ("openbsd-7.8", "1", true),
    ] {
        let record = format!(
            "TRST1:5:1:1,1:1,4:/tmp,{}:{version},{}:{evidence},",
            version.len(),
            evidence.len(),
        );
        let (directory, server) =
            scripted_server(&format!("printf '%s\\n' '{record}'"), Limits::default()).unwrap();
        let result = server.probe();
        if supported {
            assert_eq!(result.unwrap().version.raw, version);
        } else {
            assert!(matches!(
                result.unwrap_err().root_cause(),
                Error::Unsupported(_)
            ));
        }

        drop(directory);
    }
}

#[test]
fn identity_probe_preserves_non_utf8_socket_bytes() {
    let (_directory, server) = scripted_server(
        "printf 'TRST1:5:1:1,1:1,6:/tmp/\\377,3:3.8,1:1,\\n'",
        Limits::default(),
    )
    .unwrap();
    let info = server.probe().unwrap();
    assert_eq!(
        info.identity.socket_path.as_os_str().as_bytes(),
        b"/tmp/\xff"
    );
    assert_eq!(info.raw[2], b"/tmp/\xff");
}

#[test]
fn all_process_paths_preserve_configuration_after_binding() {
    let (directory, server) = scripted_server(
        "printf '%s\\n' \"$RSTMUX_PROCESS_TEST\"; pwd -P",
        Limits::default(),
    )
    .unwrap();
    let bound = server.with_bound_identity(ServerIdentity {
        pid: 1,
        start_time: 1,
        socket_path: PathBuf::from("unused-test-socket"),
        version: "test".to_string(),
    });
    let command = Command::new("display-message").unwrap();
    let expected = format!(
        "preserved\n{}\n",
        directory.path().canonicalize().unwrap().display()
    );

    for server in [&server, &bound] {
        assert_eq!(
            server.run(&command).unwrap().stdout_str().unwrap(),
            expected
        );
        assert_eq!(
            server
                .run_root_shell("ignored")
                .unwrap()
                .stdout_str()
                .unwrap(),
            expected
        );
        for mut prepared in [
            server
                .prepare_attach(&SessionId::new("$0").unwrap(), AttachOptions::default())
                .unwrap(),
            server.prepare_terminal(&command).unwrap(),
            server.prepare_default_terminal().unwrap(),
            server.prepare_foreground_server().unwrap(),
            server.prepare_root_shell("ignored").unwrap(),
        ] {
            let result = prepared.command_mut().output().unwrap();
            assert!(result.status.success());
            assert_eq!(result.stdout, expected.as_bytes());
        }
    }
}

#[test]
fn operational_failures_are_not_reported_as_absence() {
    for exit_code in [1, 23] {
        let (directory, server) = scripted_server(
            &format!("printf '%s\\n' 'error connecting to test.sock (Permission denied)' >&2; exit {exit_code}"),
            Limits::default(),
        ).unwrap();
        for result in [
            server.has_session("fixture").map(|_| ()),
            server.probe().map(|_| ()),
        ] {
            let error = result.unwrap_err();
            assert!(
                matches!(error.root_cause(), Error::Io(source) if source.kind() == ErrorKind::PermissionDenied)
            );
            let output = error.command_result().unwrap();
            assert_eq!(output.exit_code, Some(exit_code));
            assert_eq!(
                output.stderr,
                b"error connecting to test.sock (Permission denied)\n"
            );
        }

        drop(directory);
    }
}

#[test]
fn session_queries_distinguish_missing_session_from_missing_server() {
    let fixture = TmuxTestServer::new().unwrap();
    assert!(fixture.has_session("fixture").unwrap());
    assert!(fixture.has_session("fixt").unwrap());
    assert!(!fixture.has_session("absent").unwrap());
    for invalid in ["", "bad\0name"] {
        assert!(matches!(
            fixture.has_session(invalid),
            Err(Error::InvalidArgument(_))
        ));
    }

    let directory = tempdir().unwrap();
    let server =
        Server::new(Config::new().socket_path(directory.path().join("missing.sock"))).unwrap();
    assert!(matches!(
        server.has_session("fixture").unwrap_err().root_cause(),
        Error::NoServer
    ));
    assert!(matches!(
        server.probe().unwrap_err().root_cause(),
        Error::NoServer
    ));
}

#[test]
fn auxiliary_process_paths_obey_command_timeout() {
    let (_directory, server) = scripted_server(
        "exec /bin/sleep 2",
        Limits {
            command_timeout: Duration::from_millis(50),
            ..Limits::default()
        },
    )
    .unwrap();
    let start = Instant::now();
    for result in [
        server.run_root_shell("ignored").map(|_| ()),
        server.version().map(|_| ()),
        server.usage().map(|_| ()),
    ] {
        assert!(matches!(result.unwrap_err().root_cause(), Error::Timeout));
    }

    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn malformed_query_numbers_are_protocol_errors() {
    let records = [
        (
            vec!["$0", "fixture", "/tmp", "bad", "1", "0", "1", ""],
            "session_created",
        ),
        (
            vec![
                "$0", "@0", "window", "bad", "24", "1", "", "0", "0", "1", "",
            ],
            "window_width",
        ),
        (
            vec![
                "client", "", "1", "bad", "1", "80", "24", "$0", "1", "0", "",
            ],
            "client_created",
        ),
        (vec!["test", "bad", ""], "buffer_size"),
    ];
    for (fields, expected_field) in records {
        let record: String = fields
            .iter()
            .map(|value| return format!("{}:{value},", value.len()))
            .collect();
        let script = format!(
            "printf '%s\\n' 'TRST1:5:1:1,1:1,4:/tmp,3:3.8,1:1,' 'TRST1:{}:{record}' 'TRST1:0:'",
            fields.len()
        );
        let (_directory, server) = scripted_server(&script, Limits::default()).unwrap();
        let result = match expected_field {
            "session_created" => server.sessions().map(|_| ()),
            "window_width" => server.windows().map(|_| ()),
            "client_created" => server.clients().map(|_| ()),
            _ => server.buffers().map(|_| ()),
        };
        assert!(
            matches!(result, Err(Error::ProtocolSource { message, source }) if message.contains(expected_field) && source.downcast_ref::<ParseIntError>().is_some())
        );
    }
}

#[test]
fn optional_record_numbers_allow_absence_but_reject_invalid_values() {
    let (_directory, server) = scripted_server(
        "printf '%s\\n' 'TRST1:5:1:1,1:1,4:/tmp,3:3.8,1:1,' 'TRST1:3:4:test,1:0,0:,' 'TRST1:0:'",
        Limits::default(),
    )
    .unwrap();
    assert_eq!(server.buffers().unwrap().first().unwrap().created, None);
    let (_directory, server) = scripted_server(
        "printf '%s\\n' 'TRST1:5:1:1,1:1,4:/tmp,3:3.8,1:1,' 'TRST1:3:4:test,1:0,3:bad,' 'TRST1:0:'",
        Limits::default(),
    )
    .unwrap();
    assert!(
        matches!(server.buffers(), Err(Error::ProtocolSource { message, source }) if message.contains("buffer_created") && source.downcast_ref::<ParseIntError>().is_some())
    );
}
