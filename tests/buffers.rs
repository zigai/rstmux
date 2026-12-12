//! Integration tests for tmux paste buffer management and operations.

use std::fs;
use std::thread;
use std::time::Duration;

use rstmux::buffers::{BufferRef, PasteOptions};
use rstmux::input::CaptureOptions;
use rstmux::testing::TmuxTestServer;
use tempfile::NamedTempFile;

#[test]
fn test_buffer_read_write_delete() {
    let server = TmuxTestServer::new().unwrap();

    // Write a named buffer
    server
        .write_buffer(b"hello buffer world", Some("my-buf"))
        .unwrap();

    // List buffers
    let bufs = server.buffers().unwrap();
    assert!(bufs.iter().any(|b| return b.name == "my-buf"));

    // Read buffer back
    let buf_ref = BufferRef::name("my-buf").unwrap();
    let data = server.read_buffer(Some(&buf_ref)).unwrap();
    assert_eq!(data, b"hello buffer world");

    // Delete buffer
    server.delete_buffer(Some(&buf_ref)).unwrap();
    let bufs_after = server.buffers().unwrap();
    assert!(!bufs_after.iter().any(|b| return b.name == "my-buf"));
}

#[test]
fn capture_to_named_buffer_and_reject_invalid_destinations_without_mutation() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let pane = session.windows().unwrap()[0]
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap()
        .active_pane()
        .unwrap();
    let expected = pane.capture(CaptureOptions::default()).unwrap();
    let buffer = BufferRef::name("capture-destination").unwrap();

    server
        .write_buffer(b"original", Some("capture-destination"))
        .unwrap();

    let opts = CaptureOptions {
        buffer: Some("capture-destination".into()),
        ..Default::default()
    };
    assert!(pane.capture(opts.clone()).is_err());
    assert!(pane.capture_string(opts.clone()).is_err());
    assert!(pane.capture_with_title(opts.clone()).is_err());
    assert!(
        pane.capture_to_buffer(CaptureOptions {
            max_bytes: Some(0),
            ..opts.clone()
        })
        .is_err()
    );
    assert_eq!(server.read_buffer(Some(&buffer)).unwrap(), b"original");

    pane.capture_to_buffer(opts).unwrap();
    assert_eq!(server.read_buffer(Some(&buffer)).unwrap(), expected);
    for name in ["", "bad\nname", "bad\rname", "bad\0name"] {
        let invalid = CaptureOptions {
            buffer: Some(name.into()),
            ..Default::default()
        };
        assert!(pane.capture_to_buffer(invalid).is_err());
    }

    assert!(pane.capture_to_buffer(CaptureOptions::default()).is_err());
    assert_eq!(server.read_buffer(Some(&buffer)).unwrap(), expected);
}

#[test]
fn connection_bound_buffer_reads_preserve_binary_and_stop_after_close() {
    let fixture = TmuxTestServer::new().unwrap();
    let session = fixture.require_session("fixture").unwrap();
    let connection = fixture
        .open_control(session.id(), Default::default())
        .unwrap();
    let bound = connection.subprocess_server();
    let name = BufferRef::name("binary").unwrap();
    let bytes = b"rstmux-guard-server-changed\n\0\xff\r\n";
    fixture.write_buffer(bytes, Some("binary")).unwrap();

    assert_eq!(bound.read_buffer(Some(&name)).unwrap(), bytes);
    let missing = BufferRef::name("missing").unwrap();
    assert!(matches!(
        bound.read_buffer(Some(&missing)).unwrap_err().root_cause(),
        rstmux::Error::NotFound(_)
    ));
    connection.close().unwrap();
    assert!(bound.read_buffer(Some(&name)).is_err());
    assert_eq!(fixture.read_buffer(Some(&name)).unwrap(), bytes);
}

#[test]
fn test_buffer_recent_stack() {
    let server = TmuxTestServer::new().unwrap();

    // Write to recent stack (no name specified)
    server.write_buffer(b"recent payload", None).unwrap();

    // Read recent buffer
    let recent = BufferRef::recent();
    let data = server.read_buffer(Some(&recent)).unwrap();
    assert_eq!(data, b"recent payload");

    // Delete recent buffer
    server.delete_buffer(Some(&recent)).unwrap();
}

#[test]
fn test_buffer_file_operations() {
    let server = TmuxTestServer::new().unwrap();

    let temp_in = NamedTempFile::new().unwrap();
    fs::write(temp_in.path(), b"data from file").unwrap();

    // Load from file into buffer
    server
        .load_buffer_file(temp_in.path(), Some("file-buf"))
        .unwrap();

    let buf_ref = BufferRef::name("file-buf").unwrap();
    let read_back = server.read_buffer(Some(&buf_ref)).unwrap();
    assert_eq!(read_back, b"data from file");

    // Save buffer back to another file
    let temp_out = NamedTempFile::new().unwrap();
    server
        .save_buffer_file(temp_out.path(), Some("file-buf"), false)
        .unwrap();

    let saved_content = fs::read(temp_out.path()).unwrap();
    assert_eq!(saved_content, b"data from file");
}

#[test]
fn test_paste_buffer_into_pane() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let win = sess
        .windows()
        .unwrap()
        .first()
        .unwrap()
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = win.active_pane().unwrap();

    // Write buffer with a known string
    server
        .write_buffer(b"echo 'pasted-content'\n", Some("paste-test"))
        .unwrap();

    // Paste into pane
    pane.paste_buffer(PasteOptions {
        buffer: Some("paste-test".to_string()),
        ..Default::default()
    })
    .unwrap();

    thread::sleep(Duration::from_millis(150));

    let output = pane.capture_string(CaptureOptions::default()).unwrap();
    assert!(
        output.contains("pasted-content"),
        "expected pasted-content in output: {output}"
    );
}

#[cfg(unix)]
#[test]
fn test_buffer_file_non_utf8_path_round_trip() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::{env, path::PathBuf};

    let server = TmuxTestServer::new().unwrap();
    let cache = PathBuf::from(env::var_os("HOME").unwrap()).join(".cache/rstmux-tests");
    fs::create_dir_all(&cache).unwrap();
    let directory = tempfile::tempdir_in(cache).unwrap();
    let input = directory
        .path()
        .join(OsString::from_vec(b"input#\xff".to_vec()));
    let output = directory
        .path()
        .join(OsString::from_vec(b"output#\xfe".to_vec()));

    fs::write(&input, b"native bytes").unwrap();
    server.load_buffer_file(&input, Some("test")).unwrap();
    server
        .save_buffer_file(&output, Some("test"), false)
        .unwrap();
    assert_eq!(fs::read(output).unwrap(), b"native bytes");
}

#[test]
fn invalid_buffer_replacements_and_file_paths_preserve_contents() {
    use std::path::Path;

    let server = TmuxTestServer::new().unwrap();
    server.write_buffer(b"original", Some("keep")).unwrap();
    let buffer = BufferRef::name("keep").unwrap();
    assert!(matches!(
        server
            .write_buffer(b"", Some("keep"))
            .unwrap_err()
            .root_cause(),
        rstmux::Error::Unsupported(_)
    ));
    for path in [Path::new(""), Path::new("-")] {
        assert!(server.load_buffer_file(path, Some("keep")).is_err());
        assert!(server.save_buffer_file(path, Some("keep"), false).is_err());
    }
    assert_eq!(server.read_buffer(Some(&buffer)).unwrap(), b"original");
}

#[test]
fn invalid_paste_options_leave_buffer_intact() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let window = session.windows().unwrap()[0]
        .handle(server.server().clone())
        .unwrap()
        .window()
        .unwrap();
    let pane = window.active_pane().unwrap();

    server.write_buffer(b"original", Some("keep")).unwrap();
    let buffer = BufferRef::name("keep").unwrap();
    for options in [
        PasteOptions {
            buffer: Some("keep\nbad".into()),
            delete: true,
            ..Default::default()
        },
        PasteOptions {
            buffer: Some("keep".into()),
            separator: Some("\0".into()),
            delete: true,
            ..Default::default()
        },
        PasteOptions {
            buffer: Some("keep".into()),
            separator: Some(String::new()),
            replace_escapes: true,
            delete: true,
            ..Default::default()
        },
    ] {
        assert!(pane.paste_buffer(options).is_err());
        assert_eq!(server.read_buffer(Some(&buffer)).unwrap(), b"original");
    }
}

#[test]
fn control_buffer_files_resolve_relative_to_config_dir() {
    use std::collections::HashMap;
    use std::env;
    use std::path::{Path, PathBuf};

    use rstmux::{Command, Config, ControlOptions, NewSessionOptions, Program, Server};

    let cache = PathBuf::from(env::var_os("HOME").unwrap()).join(".cache/rstmux-tests");
    fs::create_dir_all(&cache).unwrap();
    let root = tempfile::Builder::new()
        .prefix("buf-rel-")
        .tempdir_in(cache)
        .unwrap();
    let daemon_dir = root.path().join("daemon");
    let client_dir = root.path().join("client");

    fs::create_dir_all(&daemon_dir).unwrap();

    fs::create_dir_all(&client_dir).unwrap();

    fs::write(daemon_dir.join("rel.txt"), b"FROM-DAEMON\n").unwrap();

    fs::write(client_dir.join("rel.txt"), b"FROM-CLIENT\n").unwrap();

    let config_file = root.path().join("tmux.conf");
    fs::write(&config_file, b"").unwrap();

    let sock = root.path().join("s");
    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());

    let mut env_map = HashMap::new();
    for key in ["PATH", "SHELL", "TERM", "LC_ALL"] {
        if let Some(val) = env::var_os(key) {
            env_map.insert(key.into(), val);
        }
    }
    env_map.insert("HOME".into(), root.path().as_os_str().to_owned());

    let daemon_srv = Server::new(
        Config::new()
            .binary(&binary)
            .socket_path(&sock)
            .config_file(&config_file)
            .env(env_map.clone())
            .dir(&daemon_dir),
    )
    .unwrap();
    let sess = daemon_srv
        .new_session(
            NewSessionOptions::default()
                .name("bufs")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let client_srv = Server::new(
        Config::new()
            .binary(&binary)
            .socket_path(&sock)
            .config_file(&config_file)
            .env(env_map)
            .dir(&client_dir),
    )
    .unwrap();

    let conn = client_srv
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let buf = BufferRef::name("rel-buf").unwrap();

    conn.server()
        .load_buffer_file(Path::new("rel.txt"), Some("rel-buf"))
        .unwrap();

    let got = client_srv.read_buffer(Some(&buf)).unwrap();
    assert_eq!(got, b"FROM-CLIENT\n");

    conn.server()
        .save_buffer_file(Path::new("saved-rel.txt"), Some("rel-buf"), false)
        .unwrap();
    assert_eq!(
        fs::read(client_dir.join("saved-rel.txt")).unwrap(),
        b"FROM-CLIENT\n"
    );
    assert!(!daemon_dir.join("saved-rel.txt").exists());

    conn.close().unwrap();

    daemon_srv
        .run(&Command::new("kill-server").unwrap())
        .unwrap();
}
