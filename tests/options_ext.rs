//! Extended options tests ported from gotmux.
//!
//! Covers option inheritance (global -> session -> window -> pane), cascade unsetting (-U),
//! schema validation, format expansion (-F), append (-a), `only_if_unset` (-o),
//! array options with sparse indices, and environment variable scopes.

use rstmux::command::{Command, CommandSequence};
use rstmux::environment::GetEnvironmentOptions;
use rstmux::error::Error;
use rstmux::options::{
    ArrayUpdate, ListOptionOptions, Scope, SetOptionOptions, UnsetOptionOptions,
};
use rstmux::testing::TmuxTestServer;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

/// Tests option inheritance from global session scope down to session scope.
#[test]
fn test_option_inheritance_global_to_session() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Set user option in global session scope
    server
        .global_session_options()
        .set_user("@inherited_probe", "global_val")
        .unwrap();

    // Read through session options; should inherit the global value
    let val = sess.options().user("@inherited_probe").unwrap();
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("global_val")));
    assert_eq!(val.local, None);
    assert_eq!(val.origin, None);
}

/// Tests that local session options override global options, and unsetting restores inheritance.
#[test]
fn test_option_local_override_and_inheritance() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Set global default
    server
        .global_session_options()
        .set_user("@override_probe", "global_default")
        .unwrap();

    // Local session override
    sess.options()
        .set_user("@override_probe", "local_override")
        .unwrap();

    let val_local = sess.options().user("@override_probe").unwrap();
    assert_eq!(
        val_local.effective.as_deref(),
        Some(OsStr::new("local_override"))
    );
    assert_eq!(
        val_local.local.as_deref(),
        Some(OsStr::new("local_override"))
    );
    assert_eq!(val_local.origin, Some(Scope::Session));

    // Unset local session option
    sess.options().unset("@override_probe").unwrap();

    // After unsetting, should fall back to global default
    let val_restored = sess.options().user("@override_probe").unwrap();
    assert_eq!(
        val_restored.effective.as_deref(),
        Some(OsStr::new("global_default"))
    );
    assert_eq!(val_restored.local, None);
    assert_eq!(val_restored.origin, None);
}

/// Tests cascading unset (-U) on window-scoped options restoring inheritance from global window.
#[test]
fn test_option_cascade_unset_from_window() {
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

    // Set global window option
    server
        .global_window_options()
        .set_user("@win_cascade_probe", "global_win_val")
        .unwrap();

    // Window inherits global window option
    let val_init = win.options().user("@win_cascade_probe").unwrap();
    assert_eq!(
        val_init.effective.as_deref(),
        Some(OsStr::new("global_win_val"))
    );

    // Set local window override
    win.options()
        .set_user("@win_cascade_probe", "local_win_val")
        .unwrap();
    assert_eq!(
        win.options()
            .user("@win_cascade_probe")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("local_win_val"))
    );

    // Unset with cascade: true (-U flag)
    win.options()
        .unset_with("@win_cascade_probe", UnsetOptionOptions { cascade: true })
        .unwrap();

    // Should fall back to global window option
    let val_after = win.options().user("@win_cascade_probe").unwrap();
    assert_eq!(
        val_after.effective.as_deref(),
        Some(OsStr::new("global_win_val"))
    );
}

/// Tests listing options with the inherited flag (-A) showing inherited entries.
#[test]
fn test_option_list_with_inherited_flag() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Query options with inherited flag
    let entries_inherited = sess
        .options()
        .list_with(ListOptionOptions {
            inherited: true,
            hooks: false,
        })
        .unwrap();
    assert!(!entries_inherited.is_empty());

    // Should contain at least one option marked as inherited
    let has_inherited = entries_inherited.iter().any(|e| return e.inherited);
    assert!(has_inherited);

    // Query options without inherited flag
    let entries_local = sess
        .options()
        .list_with(ListOptionOptions {
            inherited: false,
            hooks: false,
        })
        .unwrap();
    let _ = entries_local;
}

/// Tests listing options with the hooks flag (-H) including hook entries.
#[test]
fn test_option_list_with_hooks_flag() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Register a hook in session scope
    let cmd = Command::with_args("set-option", &["@hook_ran", "1"]).unwrap();
    let seq = CommandSequence::new(vec![cmd]);
    sess.hooks().set("after-new-window", &seq).unwrap();

    // Query options with hooks: true
    let entries = sess
        .options()
        .list_with(ListOptionOptions {
            inherited: false,
            hooks: true,
        })
        .unwrap();

    assert!(
        entries
            .iter()
            .any(|e| return e.name.contains("after-new-window"))
    );
}

/// Tests format string expansion (-F) when setting an option value.
#[test]
fn test_option_format_expansion() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Set option expanding #{session_windows}
    sess.options()
        .set_with(
            "@fmt_test",
            SetOptionOptions {
                value: Some("#{session_windows}".into()),
                expand_format: true,
                ..Default::default()
            },
        )
        .unwrap();

    let val = sess.options().user("@fmt_test").unwrap();
    // Fixture session has 1 window, so the expanded format should be "1"
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("1")));
}

/// Tests string appending (-a) to an existing option value.
#[test]
fn test_option_append_string() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Set initial value
    sess.options().set_user("@append_probe", "hello").unwrap();

    // Append to value
    sess.options()
        .set_with(
            "@append_probe",
            SetOptionOptions {
                value: Some(" world".into()),
                append: true,
                ..Default::default()
            },
        )
        .unwrap();

    let val = sess.options().user("@append_probe").unwrap();
    assert_eq!(val.effective.as_deref(), Some(OsStr::new("hello world")));
}

/// Tests the `only_if_unset` flag (-o) which succeeds if unset but prevents overwriting if already set.
#[test]
fn test_option_only_if_unset() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Set initially with only_if_unset: true
    sess.options()
        .set_with(
            "@nounset_test",
            SetOptionOptions {
                value: Some("initial_val".into()),
                only_if_unset: true,
                ..Default::default()
            },
        )
        .unwrap();

    let val1 = sess.options().user("@nounset_test").unwrap();
    assert_eq!(val1.effective.as_deref(), Some(OsStr::new("initial_val")));

    // Attempting to set with only_if_unset: true when already set should fail or prevent overwrite
    drop(sess.options().set_with(
        "@nounset_test",
        SetOptionOptions {
            value: Some("replacement_val".into()),
            only_if_unset: true,
            ..Default::default()
        },
    ));

    // Value must still be the original "initial_val"
    let val2 = sess.options().user("@nounset_test").unwrap();
    assert_eq!(val2.effective.as_deref(), Some(OsStr::new("initial_val")));
}

/// Tests toggling a boolean option without specifying an explicit value.
#[test]
fn test_option_toggle_without_value() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Set monitor-activity to "on" explicitly
    sess.options()
        .set_with(
            "monitor-activity",
            SetOptionOptions {
                value: Some("on".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        sess.options()
            .get("monitor-activity")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("on"))
    );

    // Toggle to off by passing value: None
    sess.options()
        .set_with(
            "monitor-activity",
            SetOptionOptions {
                value: None,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        sess.options()
            .get("monitor-activity")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("off"))
    );

    // Toggle back to on
    sess.options()
        .set_with(
            "monitor-activity",
            SetOptionOptions {
                value: None,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        sess.options()
            .get("monitor-activity")
            .unwrap()
            .effective
            .as_deref(),
        Some(OsStr::new("on"))
    );
}

/// Tests setting and retrieving sparse array option entries.
#[test]
fn test_array_options_sparse_indexing() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Set sparse array entries
    sess.options()
        .set_with(
            "command-alias[110]",
            SetOptionOptions {
                value: Some("val_10".into()),
                ..Default::default()
            },
        )
        .unwrap();

    sess.options()
        .set_with(
            "command-alias[150]",
            SetOptionOptions {
                value: Some("val_50".into()),
                ..Default::default()
            },
        )
        .unwrap();

    let entries = sess.options().array("command-alias").unwrap();
    let entry_10 = entries.iter().find(|e| return e.index == 110);
    let entry_50 = entries.iter().find(|e| return e.index == 150);

    assert!(entry_10.is_some());
    assert_eq!(entry_10.unwrap().value, "val_10");

    assert!(entry_50.is_some());
    assert_eq!(entry_50.unwrap().value, "val_50");
}

/// Tests updating array option entries with `ArrayUpdate` operations.
#[test]
fn test_array_options_update_array() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let updates = vec![
        ArrayUpdate {
            index: 120,
            value: Some("item_2".to_string()),
        },
        ArrayUpdate {
            index: 140,
            value: Some("item_4".to_string()),
        },
    ];

    let result = sess
        .options()
        .update_array("command-alias", &updates)
        .unwrap();
    assert_eq!(result.applied, vec![0, 1]);

    let entries = sess.options().array("command-alias").unwrap();
    assert!(
        entries
            .iter()
            .any(|e| return e.index == 120 && e.value == "item_2")
    );
    assert!(
        entries
            .iter()
            .any(|e| return e.index == 140 && e.value == "item_4")
    );

    // Unset index 2 by passing value: None
    let unsets = vec![ArrayUpdate {
        index: 120,
        value: None,
    }];
    sess.options()
        .update_array("command-alias", &unsets)
        .unwrap();

    let entries_after = sess.options().array("command-alias").unwrap();
    assert!(!entries_after.iter().any(|e| return e.index == 120));
    assert!(entries_after.iter().any(|e| return e.index == 140));
}

#[test]
fn invalid_array_update_does_not_apply_earlier_steps() {
    let server = TmuxTestServer::new().unwrap();
    let session = server.require_session("fixture").unwrap();
    let options = session.options();
    let updates = [
        ArrayUpdate {
            index: 200,
            value: Some("first=display-message first".into()),
        },
        ArrayUpdate {
            index: 201,
            value: Some("invalid\0value".into()),
        },
    ];
    assert!(matches!(
        options.update_array("command-alias", &updates),
        Err(Error::InvalidArgument(_))
    ));
    assert!(
        !options
            .array("command-alias")
            .unwrap()
            .iter()
            .any(|entry| return entry.index == 200)
    );
}

/// Tests environment variable lifecycle: set, get, unset, and remove.
#[test]
fn test_environment_variables_lifecycle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let env = sess.environment();

    // Set variable
    env.set("TEST_PORT_VAR", "my_secret_val").unwrap();
    let val = env.get("TEST_PORT_VAR").unwrap();
    assert_eq!(val.value.as_deref(), Some("my_secret_val"));
    assert!(!val.unset);

    // Unset deletes the entry; remove marks it for removal from child environments.
    env.unset("TEST_PORT_VAR").unwrap();
    let val_unset = env.get("TEST_PORT_VAR").unwrap();
    assert_eq!(val_unset.value, None);
    assert!(!val_unset.unset);
    env.remove("TEST_PORT_VAR").unwrap();
    assert!(env.get("TEST_PORT_VAR").unwrap().unset);
}

/// Tests hidden environment variables (-h flag) in global environment scope.
#[test]
fn test_environment_hidden_variables() {
    let server = TmuxTestServer::new().unwrap();
    let env = server.global_environment();

    env.set_hidden("RSTMUX_HIDDEN_ENV", "classified").unwrap();
    assert_eq!(env.get("RSTMUX_HIDDEN_ENV").unwrap().value, None);
    let val = env
        .get_with("RSTMUX_HIDDEN_ENV", GetEnvironmentOptions { hidden: true })
        .unwrap();
    assert_eq!(val.value.as_deref(), Some("classified"));
    assert!(val.hidden);
}

/// Tests listing environment variables and finding set entries.
#[test]
fn test_environment_list_entries() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let env = sess.environment();

    env.set("RSTMUX_LIST_A", "val_a").unwrap();
    env.set("RSTMUX_LIST_B", "val_b").unwrap();

    let entries = env.list().unwrap();
    assert_eq!(
        entries
            .iter()
            .find(|entry| return entry.name == "RSTMUX_LIST_A")
            .and_then(|entry| return entry.value.value.as_deref()),
        Some("val_a")
    );
    assert_eq!(
        entries
            .iter()
            .find(|entry| return entry.name == "RSTMUX_LIST_B")
            .and_then(|entry| return entry.value.value.as_deref()),
        Some("val_b")
    );
}

/// Tests strongly-typed options boundary and edge values across server and session scopes.
#[test]
fn test_typed_options_boundary_values() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Server escape-time at 0 ms
    server.options().set_escape_time(0).unwrap();
    assert_eq!(server.options().escape_time().unwrap().effective, Some(0));

    // Server buffer-limit
    server.options().set_buffer_limit(10).unwrap();
    assert_eq!(server.options().buffer_limit().unwrap().effective, Some(10));

    // Session mouse flag toggle
    sess.options().set_mouse(true).unwrap();
    assert_eq!(sess.options().mouse().unwrap().effective, Some(true));
    sess.options().set_mouse(false).unwrap();
    assert_eq!(sess.options().mouse().unwrap().effective, Some(false));

    // Session history-limit
    sess.options().set_history_limit(2000).unwrap();
    assert_eq!(
        sess.options().history_limit().unwrap().effective,
        Some(2000)
    );

    // Session titles flag
    sess.options().set_titles(true).unwrap();
    assert_eq!(sess.options().titles().unwrap().effective, Some(true));
}

/// Tests schema validation: invalid option names, NUL characters, and empty names are rejected.
#[test]
fn test_options_validation_invalid_inputs() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    // Empty option name
    let err_empty = sess.options().set_with("", SetOptionOptions::default());
    assert!(matches!(err_empty, Err(Error::InvalidArgument(_))));

    // Option name with embedded NUL
    let err_nul_name = sess
        .options()
        .set_with("opt\0name", SetOptionOptions::default());
    assert!(matches!(err_nul_name, Err(Error::InvalidArgument(_))));

    // Option value with embedded NUL
    let err_nul_val = sess.options().set_with(
        "@valid_name",
        SetOptionOptions {
            value: Some("val\0embedded".into()),
            ..Default::default()
        },
    );
    assert!(matches!(err_nul_val, Err(Error::InvalidArgument(_))));

    // Invalid environment variable name
    let err_invalid_env = sess.environment().set("invalid=env", "val");
    assert!(matches!(err_invalid_env, Err(Error::InvalidArgument(_))));
}

#[test]
fn user_option_values_round_trip_as_bytes() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let values: [&[u8]; 6] = [
        b"\xff\xfe",
        b"a;",
        b"#{session_name}",
        b"line1\nline2",
        b"/tmp/caf\xe9/\"quoted\" 'single' $HOME",
        "caf\u{e9} \u{1f600}".as_bytes(),
    ];

    for (index, value) in values.iter().enumerate() {
        let name = format!("@bytes{index}");
        let value = OsStr::from_bytes(value);
        sess.options().set_user(&name, value).unwrap();

        assert_eq!(
            sess.options().user(&name).unwrap().effective.as_deref(),
            Some(value),
            "{name}"
        );
    }
}

#[test]
fn option_value_with_nul_is_rejected_before_tmux() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    assert!(sess.options().set_user("@nul", "a\0b").is_err());
    assert_eq!(sess.options().user("@nul").unwrap().effective, None);
}

#[test]
fn format_returns_bytes_tmux_produced() {
    let server = TmuxTestServer::new().unwrap();
    server
        .options()
        .set_user("@raw", OsStr::from_bytes(b"\xffok"))
        .unwrap();

    assert_eq!(server.format(None, "#{@raw}").unwrap(), b"\xffok");
}
