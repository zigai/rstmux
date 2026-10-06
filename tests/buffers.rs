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
fn test_buffer_file_non_utf8_path_rejected() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    let server = TmuxTestServer::new().unwrap();
    let invalid_path = Path::new(OsStr::from_bytes(b"/tmp/\xff"));
    let res = server.load_buffer_file(invalid_path, Some("test"));
    assert!(res.is_err());
    let err_msg = res.unwrap_err().to_string();
    assert!(err_msg.contains("not valid UTF-8"));
}
