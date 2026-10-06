//! Process configuration, deadlines, and operational error propagation.

use std::collections::HashMap;
use std::fs::{Permissions, set_permissions, write};
use std::io::{self, ErrorKind};
use std::num::ParseIntError;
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
    let directory = tempdir()?;
    let binary = directory.path().join("tmux-test");
    write(&binary, format!("#!/bin/sh\n{script}\n"))?;
    set_permissions(&binary, Permissions::from_mode(0o700))?;
    wait_until_executable(&binary)?;
    let server = Server::new(Config {
        binary,
        env: Some(HashMap::from([(
            "RSTMUX_PROCESS_TEST".to_string(),
            "preserved".to_string(),
        )])),
        dir: Some(directory.path().to_path_buf()),
        limits,
        ..Config::default()
    })?;
    return Ok((directory, server));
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
            assert!(matches!(result, Err(Error::CommandFailed {
                exit_code: Some(code), stderr, ..
            }) if code == exit_code && stderr.contains("Permission denied")));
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
        server.has_session("fixture"),
        Err(Error::NoServer)
    ));
    assert!(matches!(server.probe(), Err(Error::NoServer)));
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
        assert!(matches!(result, Err(Error::Timeout)));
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
        let script = if expected_field == "buffer_size" {
            format!("printf '%s\\n' 'TRST1:{}:{record}'", fields.len())
        } else {
            format!(
                "printf '%s\\n' 'TRST1:4:1:1,1:1,4:/tmp,3:3.8,' 'TRST1:{}:{record}'",
                fields.len()
            )
        };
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
    let (_directory, server) =
        scripted_server("printf '%s\\n' 'TRST1:3:4:test,1:0,0:,'", Limits::default()).unwrap();
    assert_eq!(server.buffers().unwrap().first().unwrap().created, None);
    let (_directory, server) = scripted_server(
        "printf '%s\\n' 'TRST1:3:4:test,1:0,3:bad,'",
        Limits::default(),
    )
    .unwrap();
    assert!(
        matches!(server.buffers(), Err(Error::ProtocolSource { message, source }) if message.contains("buffer_created") && source.downcast_ref::<ParseIntError>().is_some())
    );
}
