//! Integration tests for environment variable scopes, resource arrays, and concurrent operations.

use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rstmux::create::{NewSessionOptions, NewWindowOptions, Program};
use rstmux::environment::{EnvironmentValue, GetEnvironmentOptions, ListEnvironmentOptions};
use rstmux::error::Error;
use rstmux::options::ArrayUpdate;
use rstmux::testing::TmuxTestServer;

/// Verifies setting, retrieving, listing, and removing global environment variables.
#[test]
fn test_environment_global_set_get_list() {
    let server = TmuxTestServer::new().unwrap();
    let env = server.global_environment();

    // Set and get
    env.set("RSTMUX_GLOBAL_VAR", "initial_val").unwrap();
    assert_eq!(
        env.get("RSTMUX_GLOBAL_VAR").unwrap().value,
        Some("initial_val".to_string())
    );

    // List
    let list = env.list().unwrap();
    assert_eq!(
        list.iter()
            .find(|entry| return entry.name == "RSTMUX_GLOBAL_VAR")
            .unwrap()
            .value
            .value
            .as_deref(),
        Some("initial_val")
    );

    // Unset removes the entry from the table.
    env.unset("RSTMUX_GLOBAL_VAR").unwrap();
    assert_eq!(
        env.get("RSTMUX_GLOBAL_VAR").unwrap(),
        EnvironmentValue::default()
    );

    return;
}

/// Verifies session environment overrides global values while preserving isolation between sessions.
#[test]
fn test_environment_session_isolation() {
    let server = TmuxTestServer::new().unwrap();
    let sess1 = server.require_session("fixture").unwrap();
    let sess2 = server
        .new_session(NewSessionOptions::default().name("other_sess"))
        .unwrap();

    let global = server.global_environment();
    global.set("SHARED_ENV_VAR", "global_base").unwrap();

    sess1
        .environment()
        .set("SHARED_ENV_VAR", "sess1_override")
        .unwrap();

    sess2
        .environment()
        .set("SHARED_ENV_VAR", "sess2_override")
        .unwrap();

    assert_eq!(
        sess1.environment().get("SHARED_ENV_VAR").unwrap().value,
        Some("sess1_override".to_string())
    );
    assert_eq!(
        sess2.environment().get("SHARED_ENV_VAR").unwrap().value,
        Some("sess2_override".to_string())
    );
    assert_eq!(
        global.get("SHARED_ENV_VAR").unwrap().value,
        Some("global_base".to_string())
    );

    return;
}

/// Verifies environment variables preserve values with quotes, shell metacharacters, and empty strings.
#[test]
fn test_environment_special_characters() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let local = sess.environment();

    let test_cases = [
        "local\n'\";$()#{pane_id}",
        "",
        "key=value=more",
        "  leading and trailing  ",
        "nested/path/value:with:colons",
    ];

    for (i, val) in test_cases.iter().enumerate() {
        let name = format!("SPECIAL_VAR_{i}");
        local.set(&name, val).unwrap();
        assert_eq!(
            local.get(&name).unwrap().value.as_deref(),
            Some(*val),
            "mismatch for value {val:?}"
        );
    }

    return;
}

/// Verifies `set_hidden` sets a hidden environment variable (-h flag).
#[test]
fn test_environment_hidden() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let local = sess.environment();

    local
        .set_hidden("SECRET_AUTH_TOKEN", "super_secret_value")
        .unwrap();

    assert_eq!(
        local.get("SECRET_AUTH_TOKEN").unwrap(),
        EnvironmentValue::default()
    );
    assert_eq!(
        local
            .get_with("SECRET_AUTH_TOKEN", GetEnvironmentOptions { hidden: true })
            .unwrap(),
        EnvironmentValue {
            value: Some("super_secret_value".to_string()),
            unset: false,
            hidden: true,
        }
    );
    assert!(
        !local
            .list()
            .unwrap()
            .iter()
            .any(|entry| return entry.name == "SECRET_AUTH_TOKEN")
    );
    let hidden = local
        .list_with(ListEnvironmentOptions { hidden: true })
        .unwrap();
    assert_eq!(
        hidden
            .iter()
            .find(|entry| return entry.name == "SECRET_AUTH_TOKEN")
            .unwrap()
            .value,
        EnvironmentValue {
            value: Some("super_secret_value".to_string()),
            unset: false,
            hidden: true,
        }
    );

    return;
}

/// Verifies semantic difference between remove (-r) and unset (-u).
#[test]
fn test_environment_remove_vs_unset() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let global = server.global_environment();
    let local = sess.environment();

    global.set("CASCADE_VAR", "orig_global").unwrap();

    // 1. Initial state: not in session scope
    assert_eq!(
        local.get("CASCADE_VAR").unwrap(),
        EnvironmentValue::default()
    );

    // 2. Remove in session (-r): explicitly removes/hides from session children (-CASCADE_VAR)
    local.remove("CASCADE_VAR").unwrap();
    let list_after_remove = local.list().unwrap();
    assert_eq!(
        local.get("CASCADE_VAR").unwrap(),
        EnvironmentValue {
            value: None,
            unset: true,
            hidden: false
        }
    );
    assert_eq!(
        list_after_remove
            .iter()
            .find(|entry| return entry.name == "CASCADE_VAR")
            .unwrap()
            .value,
        EnvironmentValue {
            value: None,
            unset: true,
            hidden: false
        }
    );

    // 3. Unset in session (-u): clears the removal directive completely
    local.unset("CASCADE_VAR").unwrap();
    let list_after_unset = local.list().unwrap();
    assert!(
        !list_after_unset
            .iter()
            .any(|entry| return entry.name == "CASCADE_VAR")
    );

    return;
}

/// Verifies child process window inherits global and session variables, respecting unset variables.
#[test]
fn test_environment_child_inheritance() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();

    let global = server.global_environment();
    let local = sess.environment();

    global
        .set("RSTMUX_CHILD_INHERITED", "inherited_ok")
        .unwrap();

    local.set("RSTMUX_CHILD_SESSION", "session_ok").unwrap();
    local.unset("RSTMUX_CHILD_SUPPRESSED").unwrap();

    let dir = tempfile::tempdir().unwrap();
    let out_file = dir.path().join("child_env_result");
    let out_str = out_file.to_string_lossy().to_string();

    let script = format!(
        "printf '%s|%s|%s' \"${{RSTMUX_CHILD_INHERITED-absent}}\" \"${{RSTMUX_CHILD_SESSION-absent}}\" \"${{RSTMUX_CHILD_SUPPRESSED-absent}}\" > \"{out_str}\""
    );

    sess.new_window(
        NewWindowOptions::default()
            .name("env_child_win")
            .program(Program::exec_with_args("/bin/sh", &["-c", &script])),
    )
    .unwrap();

    // Await output file written by child process
    let mut content = String::new();
    let deadline = Instant::now() + Duration::from_secs(5);

    while Instant::now() < deadline {
        if let Ok(c) = fs::read_to_string(&out_file)
            && !c.is_empty()
        {
            content = c;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    assert_eq!(
        content, "inherited_ok|session_ok|absent",
        "unexpected child environment output"
    );

    return;
}

/// Verifies names tmux stores but that are not shell identifiers round-trip.
#[test]
fn test_environment_non_identifier_names_round_trip() {
    let server = TmuxTestServer::new().unwrap();
    let env = server.global_environment();

    for name in [
        "BASH_FUNC_fixture%%",
        "A-B",
        "1A",
        "a;b",
        "a\"b",
        "$HOME",
        "~x",
        "#{pid}",
        "-u",
    ] {
        env.set(name, "() { :; }").unwrap();
        assert_eq!(
            env.get(name).unwrap().value.as_deref(),
            Some("() { :; }"),
            "{name:?}"
        );

        env.remove(name).unwrap();
        assert_eq!(
            env.get(name).unwrap(),
            EnvironmentValue {
                value: None,
                unset: true,
                hidden: false
            },
            "{name:?} after remove"
        );
    }
}

/// Verifies invalid environment variable names are rejected with `InvalidArgument`.
#[test]
fn test_environment_invalid_names() {
    let server = TmuxTestServer::new().unwrap();
    let env = server.global_environment();

    let bad_names = [
        "",
        "bad\tname",
        "bad\nname",
        "bad=name",
        "bad name",
        "bad\0name",
        "=bad",
        "a space",
    ];

    for bad in bad_names {
        assert!(
            matches!(env.get(bad), Err(Error::InvalidArgument(_))),
            "expected InvalidArgument for get({bad:?})"
        );
        assert!(
            matches!(env.set(bad, "val"), Err(Error::InvalidArgument(_))),
            "expected InvalidArgument for set({bad:?})"
        );
        assert!(
            matches!(env.set_hidden(bad, "val"), Err(Error::InvalidArgument(_))),
            "expected InvalidArgument for set_hidden({bad:?})"
        );
        assert!(
            matches!(env.unset(bad), Err(Error::InvalidArgument(_))),
            "expected InvalidArgument for unset({bad:?})"
        );
        assert!(
            matches!(env.remove(bad), Err(Error::InvalidArgument(_))),
            "expected InvalidArgument for remove({bad:?})"
        );
    }

    return;
}

/// Verifies batch updates to array options, including setting multiple indices and unsetting.
#[test]
fn test_array_options_batch_updates() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let opts = sess.options();

    // Apply batch updates to command-alias array
    let updates = [
        ArrayUpdate {
            index: 10,
            value: Some("test_alias_one=display-message one".to_string()),
        },
        ArrayUpdate {
            index: 20,
            value: Some("test_alias_two=display-message two".to_string()),
        },
    ];

    opts.update_array("command-alias", &updates).unwrap();

    let arr = opts.array("command-alias").unwrap();
    let entry_10 = arr.iter().find(|e| return e.index == 10);
    let entry_20 = arr.iter().find(|e| return e.index == 20);

    assert!(entry_10.is_some(), "missing array index 10");
    assert!(entry_20.is_some(), "missing array index 20");
    assert!(entry_10.unwrap().value.contains("test_alias_one"));
    assert!(entry_20.unwrap().value.contains("test_alias_two"));

    // Now unset index 20
    let unset_update = [ArrayUpdate {
        index: 20,
        value: None,
    }];
    opts.update_array("command-alias", &unset_update).unwrap();

    let arr_after = opts.array("command-alias").unwrap();
    assert!(arr_after.iter().any(|e| return e.index == 10));
    assert!(!arr_after.iter().any(|e| return e.index == 20));

    return;
}

/// Verifies concurrent queries across multiple threads execute safely without race conditions.
#[test]
fn test_concurrent_server_queries() {
    let server = TmuxTestServer::new().unwrap();
    let server_arc = Arc::new(server);

    let mut handles = Vec::new();
    let concurrency = 20;

    for i in 0..concurrency {
        let s = Arc::clone(&server_arc);
        let h = thread::spawn(move || {
            let sess = s.require_session("fixture").unwrap();
            for _ in 0..5 {
                let sessions = s.sessions().unwrap();
                assert!(!sessions.is_empty());

                let windows = sess.windows().unwrap();
                assert!(!windows.is_empty());

                let titles = sess.options().titles().unwrap().effective;
                let _ = titles;

                let env_map = sess.environment().list().unwrap();
                let _ = env_map;
            }

            return i;
        });
        handles.push(h);
    }

    for h in handles {
        let res = h.join().unwrap();
        let _ = res;
    }

    return;
}

/// Verifies concurrent window creation and destruction across multiple threads.
#[test]
fn test_concurrent_window_lifecycle() {
    let server = TmuxTestServer::new().unwrap();
    let server_arc = Arc::new(server);

    let mut handles = Vec::new();
    let concurrency = 8;

    for i in 0..concurrency {
        let s = Arc::clone(&server_arc);
        let h = thread::spawn(move || {
            let sess = s.require_session("fixture").unwrap();
            let win_name = format!("scratch-conc-{i}");

            let link = sess
                .new_window(NewWindowOptions::default().name(&win_name))
                .unwrap();
            let win = link.window().unwrap();

            assert!(win.active_pane().is_ok());
            win.kill().unwrap();

            return;
        });
        handles.push(h);
    }

    for h in handles {
        h.join().unwrap();
    }

    return;
}
