//! Integration tests for scoped configuration options across all scopes.

use std::error::Error as StdError;
use std::ffi::OsStr;

use rstmux::options::{ArrayUpdate, ListOptionOptions, Scope};
use rstmux::testing::TmuxTestServer;

#[test]
fn test_server_options() {
    let server = TmuxTestServer::new().unwrap();
    let opts = server.options();

    // escape-time
    opts.set_escape_time(250).unwrap();
    assert_eq!(opts.escape_time().unwrap().effective, Some(250));

    // buffer-limit
    opts.set_buffer_limit(50).unwrap();
    assert_eq!(opts.buffer_limit().unwrap().effective, Some(50));

    // exit-empty
    opts.set_exit_empty(false).unwrap();
    assert_eq!(opts.exit_empty().unwrap().effective, Some(false));
}

#[test]
fn test_session_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    // mouse
    opts.set_mouse(true).unwrap();
    assert_eq!(opts.mouse().unwrap().effective, Some(true));

    opts.set_mouse(false).unwrap();
    assert_eq!(opts.mouse().unwrap().effective, Some(false));

    // history-limit
    opts.set_history_limit(5000).unwrap();
    assert_eq!(opts.history_limit().unwrap().effective, Some(5000));

    // titles
    opts.set_titles(true).unwrap();
    assert_eq!(opts.titles().unwrap().effective, Some(true));
}

#[test]
fn test_window_options() {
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
    let opts = win.options();

    // aggressive-resize
    opts.set_aggressive_resize(true).unwrap();
    assert_eq!(opts.aggressive_resize().unwrap().effective, Some(true));

    // automatic-rename
    opts.set_automatic_rename(false).unwrap();
    assert_eq!(opts.automatic_rename().unwrap().effective, Some(false));

    // synchronize-panes
    opts.set_synchronize_panes(true).unwrap();
    assert_eq!(opts.synchronize_panes().unwrap().effective, Some(true));
}

#[test]
fn test_pane_options() {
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
    let opts = pane.options();

    // allow-rename
    opts.set_allow_rename(false).unwrap();
    assert_eq!(opts.allow_rename().unwrap().effective, Some(false));

    // alternate-screen
    opts.set_alternate_screen(true).unwrap();
    assert_eq!(opts.alternate_screen().unwrap().effective, Some(true));
}

#[test]
fn test_user_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    // Set custom @my-user-opt
    opts.set_user("@my-user-opt", "custom-value").unwrap();
    assert_eq!(
        opts.user("@my-user-opt").unwrap().effective.as_deref(),
        Some(OsStr::new("custom-value"))
    );
}

#[test]
fn empty_user_value_and_explicit_names() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();
    assert!(opts.set_user("missing-prefix", "x").is_err());
    opts.set_user("@empty", "").unwrap();
    let value = opts.user("@empty").unwrap();
    assert_eq!(value.local.as_deref(), Some(OsStr::new("")));
    assert_eq!(value.effective.as_deref(), Some(OsStr::new("")));
    assert_eq!(value.origin, Some(Scope::Session));
    opts.unset_user("@empty").unwrap();
    assert_eq!(opts.user("@empty").unwrap().effective, None);
}

#[test]
fn scalar_option_preserves_boundary_like_multiline_value() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let options = session.options();
    let text = "before\nTRST-OPTION-LOCAL-END\nafter";
    options.set_user("@multiline", text).unwrap();
    let value = options.user("@multiline").unwrap();
    assert_eq!(value.local.as_deref(), Some(OsStr::new(text)));
    assert_eq!(value.effective.as_deref(), Some(OsStr::new(text)));
}

#[test]
fn test_array_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    // Update terminal-features or command-alias array
    opts.update_array(
        "command-alias",
        &[ArrayUpdate {
            index: 100,
            value: Some("myalias=split-window -h".to_string()),
        }],
    )
    .unwrap();

    let arr = opts.array("command-alias").unwrap();
    assert!(
        arr.iter()
            .any(|e| return e.index == 100 && e.value.contains("myalias"))
    );
}

#[test]
fn test_list_options() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    opts.set_mouse(true).unwrap();
    let entries = opts.list().unwrap();
    assert!(!entries.is_empty());
    assert!(entries.iter().any(|e| return e.name == "mouse"));

    let inherited_entries = opts
        .list_with(ListOptionOptions {
            inherited: true,
            ..Default::default()
        })
        .unwrap();
    assert!(
        inherited_entries
            .iter()
            .any(|e| return e.name == "base-index")
    );
}

#[test]
#[expect(
    clippy::panic_in_result_fn,
    reason = "assertions define test failures while Result propagates fixture setup errors"
)]
fn malformed_array_index_retains_validation_error() -> Result<(), Box<dyn StdError>> {
    use std::env;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use rstmux::{Config, Error, Server};

    let cache = PathBuf::from(env::var_os("HOME").ok_or("HOME is unset")?).join(".cache");
    let directory = tempfile::Builder::new()
        .prefix("rstmux-option-")
        .tempdir_in(cache)?;
    let binary = directory.path().join("tmux");
    fs::write(
        &binary,
        "#!/bin/sh\nprintf 'rstmux-guard-ok\\nsample[01] value\\n'\n",
    )?;
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700))?;
    let server = Server::new(Config::new().binary(binary))?;
    let Err(error) = server.options().array("sample") else {
        return Err("malformed array index was accepted".into());
    };
    assert!(
        matches!(&error, Error::ProtocolSource { source, .. } if matches!(source.downcast_ref::<Error>(), Some(Error::InvalidArgument(_)))),
        "{error:?}"
    );
    return Ok(());
}
