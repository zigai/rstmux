//! Integration and contract tests for tmux client terminals, client flags,
//! interactive menus, popup window options, prompt options, and terminal refresh.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rstmux::clients::{
    ClientFlag, DisplayPanesOptions, Menu, MenuItem, MenuOptions, PopupOptions, PromptOptions,
    RefreshOptions,
};
use rstmux::control::ControlOptions;
use rstmux::create::{Program, Size};
use rstmux::error::Error;
use rstmux::input::Key;
use rstmux::testing::TmuxTestServer;

/// Tests `ClientFlag` constants, custom instances, equality, cloning, and `HashSet` deduplication.
#[test]
fn test_client_flag_constants_and_types() {
    assert_eq!(ClientFlag::READ_ONLY, "read-only");
    assert_eq!(ClientFlag::SUSPENDED, "suspended");
    assert_eq!(ClientFlag::WAIT_EXIT, "waitexit");

    let f1 = ClientFlag(ClientFlag::READ_ONLY.to_string());
    let f2 = ClientFlag("read-only".to_string());
    let f3 = ClientFlag(ClientFlag::SUSPENDED.to_string());

    assert_eq!(f1, f2);
    assert_ne!(f1, f3);

    let mut flags = HashSet::new();
    flags.insert(f1);
    flags.insert(f2);
    flags.insert(f3);

    assert_eq!(flags.len(), 2, "duplicate flags should be deduplicated");
}

/// Tests `MenuItem` entry constructor, shortcut key binding, command dispatch string,
/// and separator construction.
#[test]
fn test_menu_item_entry_and_separator() {
    let key = Key::new("x").unwrap();
    let item = MenuItem::entry(
        "Close Pane",
        Some(key.clone()),
        Some("kill-pane".to_string()),
    );

    assert_eq!(
        item,
        MenuItem::Entry {
            name: "Close Pane".to_string(),
            key: Some(key),
            command: Some("kill-pane".to_string()),
        }
    );
    assert!(!item.is_separator());

    let sep = MenuItem::separator();
    assert!(sep.is_separator());
    assert_eq!(sep, MenuItem::Separator);
}

/// Tests menu items without shortcut keys or commands (such as section headers or mouse-only items).
#[test]
fn test_menu_item_keyless_and_commandless() {
    let header = MenuItem::entry("Section Title", None, None);
    assert_eq!(
        header,
        MenuItem::Entry {
            name: "Section Title".to_string(),
            key: None,
            command: None,
        }
    );
    assert!(!header.is_separator());

    let mouse_only = MenuItem::entry(
        "Click Me",
        None,
        Some("display-message 'clicked'".to_string()),
    );
    assert_eq!(
        mouse_only,
        MenuItem::Entry {
            name: "Click Me".to_string(),
            key: None,
            command: Some("display-message 'clicked'".to_string()),
        }
    );
}

/// Tests `Menu` container initialization with title and ordered sequence of items and separators.
#[test]
fn test_menu_construction() {
    let items = vec![
        MenuItem::entry(
            "Item One",
            Some(Key::new("1").unwrap()),
            Some("cmd1".to_string()),
        ),
        MenuItem::separator(),
        MenuItem::entry(
            "Item Two",
            Some(Key::new("2").unwrap()),
            Some("cmd2".to_string()),
        ),
    ];

    let menu = Menu::new("Window Actions", items);
    assert_eq!(menu.title, "Window Actions");
    assert_eq!(menu.items.len(), 3);
    assert!(!menu.items[0].is_separator());
    assert!(menu.items[1].is_separator());
    assert!(!menu.items[2].is_separator());
}

/// Tests default `MenuOptions` configuration, ensuring flags default to false and options to None.
#[test]
fn test_menu_options_defaults() {
    let opts = MenuOptions::default();
    assert!(!opts.mouse);
    assert!(!opts.require_click);
    assert!(opts.x.is_none());
    assert!(opts.y.is_none());
    assert!(opts.style.is_none());
    assert!(opts.border_style.is_none());
    assert!(opts.border_lines.is_none());
}

/// Tests configuring all `MenuOptions` positioning, border, and interaction flags.
#[test]
fn test_menu_options_flags() {
    let opts = MenuOptions {
        mouse: true,
        require_click: true,
        x: Some("C".to_string()),
        y: Some("M".to_string()),
        style: Some("fg=white,bg=black".to_string()),
        selected_style: Some("fg=black,bg=yellow".to_string()),
        border_style: Some("fg=green".to_string()),
        border_lines: Some("rounded".to_string()),
    };

    assert!(opts.mouse);
    assert!(opts.require_click);
    assert_eq!(opts.x.as_deref(), Some("C"));
    assert_eq!(opts.y.as_deref(), Some("M"));
    assert_eq!(opts.border_lines.as_deref(), Some("rounded"));
}

/// Tests default `PopupOptions` values, ensuring all flags are false and properties are None.
#[test]
fn test_popup_options_defaults() {
    let opts = PopupOptions::default();
    assert!(opts.dir.is_none());
    assert!(opts.env.is_none());
    assert!(opts.width.is_none());
    assert!(opts.height.is_none());
    assert!(opts.x.is_none());
    assert!(opts.y.is_none());
    assert!(opts.style.is_none());
    assert!(opts.border_style.is_none());
    assert!(opts.border_lines.is_none());
    assert!(opts.title.is_none());
    assert!(!opts.close_on_exit);
    assert!(!opts.close_on_exit_always);
    assert!(!opts.no_border);
    assert!(!opts.close_current);
    assert!(!opts.any_key);
    assert!(!opts.reset);
    assert!(opts.program.is_none());
}

/// Tests configuring `PopupOptions` geometry dimensions, alignment, styles, directory, and env.
#[test]
fn test_popup_options_geometry_and_styling() {
    let mut env = HashMap::new();
    env.insert("FOO".to_string(), "bar".to_string());

    let opts = PopupOptions {
        dir: Some(PathBuf::from("/tmp")),
        env: Some(env),
        width: Some("80%".to_string()),
        height: Some("60%".to_string()),
        x: Some("10".to_string()),
        y: Some("5".to_string()),
        style: Some("bg=black".to_string()),
        border_style: Some("fg=cyan".to_string()),
        border_lines: Some("double".to_string()),
        title: Some("Popup Window".to_string()),
        close_on_exit: true,
        close_on_exit_always: false,
        no_border: false,
        close_current: false,
        any_key: false,
        reset: false,
        program: Some(Program::shell("ls -la")),
    };

    assert_eq!(opts.width.as_deref(), Some("80%"));
    assert_eq!(opts.height.as_deref(), Some("60%"));
    assert_eq!(opts.title.as_deref(), Some("Popup Window"));
    assert_eq!(opts.border_lines.as_deref(), Some("double"));
    assert!(opts.close_on_exit);
    assert!(opts.program.is_some());
}

/// Tests `PopupOptions` behavior flags: close on exit, always close, borderless, any key, and reset.
#[test]
fn test_popup_options_behavior_flags() {
    let opts = PopupOptions {
        close_on_exit_always: true,
        no_border: true,
        close_current: true,
        any_key: true,
        reset: true,
        ..Default::default()
    };

    assert!(opts.close_on_exit_always);
    assert!(opts.no_border);
    assert!(opts.close_current);
    assert!(opts.any_key);
    assert!(opts.reset);
}

/// Tests configuring `PromptOptions` input field defaults, numeric constraint, and command template.
#[test]
fn test_prompt_options_flags_and_template() {
    let opts = PromptOptions {
        default_text: Some("default-name".to_string()),
        single_char: true,
        numeric: true,
        template: Some("rename-session '%%'".to_string()),
    };

    assert_eq!(opts.default_text.as_deref(), Some("default-name"));
    assert!(opts.single_char);
    assert!(opts.numeric);
    assert_eq!(opts.template.as_deref(), Some("rename-session '%%'"));
}

/// Tests configuring `RefreshOptions` terminal dimensions, cursor reset, status refresh, and scrolling.
#[test]
fn test_refresh_options_geometry_and_scroll() {
    let opts = RefreshOptions {
        status: true,
        cursor: true,
        scroll_down: Some(10),
        scroll_up: Some(5),
        scroll_left: Some(2),
        scroll_right: Some(4),
        size: Some(Size {
            width: 120,
            height: 40,
        }),
        clipboard: true,
        ..Default::default()
    };

    assert!(opts.status);
    assert!(opts.cursor);
    assert_eq!(opts.scroll_down, Some(10));
    assert_eq!(opts.scroll_up, Some(5));
    assert_eq!(opts.scroll_left, Some(2));
    assert_eq!(opts.scroll_right, Some(4));
    assert_eq!(
        opts.size,
        Some(Size {
            width: 120,
            height: 40,
        })
    );
    assert!(opts.clipboard);
}

/// Tests configuring `DisplayPanesOptions` display duration and command template.
#[test]
fn test_display_panes_options_flags() {
    let opts = DisplayPanesOptions {
        duration_ms: Some(3000),
        ignore_keys: true,
        template: Some("select-pane -t '%%'".to_string()),
    };

    assert_eq!(opts.duration_ms, Some(3000));
    assert!(opts.ignore_keys);
    assert_eq!(opts.template.as_deref(), Some("select-pane -t '%%'"));
}

/// Verifies that passing a message with an embedded NUL character to a client terminal
/// is immediately rejected as an `InvalidArgument` error.
#[test]
fn test_client_message_validation_nul() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    let res = client.message("hello\0world");
    assert!(
        matches!(res, Err(Error::InvalidArgument(_))),
        "expected InvalidArgument on NUL byte in message"
    );

    conn.close().unwrap();
}

/// Verifies that passing a prompt string with an embedded NUL character is immediately
/// rejected as an `InvalidArgument` error.
#[test]
fn test_client_prompt_validation_nul() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    let res = client.prompt("Enter name:\0", PromptOptions::default());
    assert!(
        matches!(res, Err(Error::InvalidArgument(_))),
        "expected InvalidArgument on NUL byte in prompt text"
    );
    for opts in [
        PromptOptions {
            default_text: Some("bad\0initial".to_string()),
            ..Default::default()
        },
        PromptOptions {
            template: Some("display-message bad\0template".to_string()),
            ..Default::default()
        },
        PromptOptions {
            single_char: true,
            numeric: true,
            ..Default::default()
        },
    ] {
        assert!(matches!(
            client.prompt("Name:", opts),
            Err(Error::InvalidArgument(_))
        ));
    }

    conn.close().unwrap();
}

/// Exercises `refresh-client` and `display-panes` on an active client connection.
#[test]
fn test_client_refresh_and_display_panes_live() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    client
        .refresh(RefreshOptions {
            status: true,
            cursor: true,
            ..Default::default()
        })
        .unwrap();

    client
        .display_panes(DisplayPanesOptions::default())
        .unwrap();

    conn.close().unwrap();
}

/// A control client cannot display an interactive popup.
#[test]
fn test_control_client_popup_is_unsupported() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();
    let client = conn.client().unwrap();

    let result = client.popup(
        PopupOptions {
            width: Some("60%".to_string()),
            height: Some("40%".to_string()),
            title: Some("Status Popup".to_string()),
            close_on_exit: true,
            program: Some(Program::shell("echo popup-done")),
            ..Default::default()
        },
        Instant::now() + Duration::from_secs(5),
    );
    assert!(matches!(result, Err(Error::TransportUnsupported(_))));

    assert!(matches!(
        client.close_popup().unwrap_err().root_cause(),
        Error::TransportUnsupported(_)
    ));

    conn.close().unwrap();
}

/// Exercises querying clients from the server and inspecting `ClientInfo` metadata
/// (name, control mode, dimensions, and flags).
#[test]
fn test_server_clients_query_and_handle() {
    let server = TmuxTestServer::new().unwrap();
    let sess = server.require_session("fixture").unwrap();
    let conn = server
        .open_control(sess.id(), ControlOptions::default())
        .unwrap();

    let clients = server.clients().unwrap();
    assert!(
        !clients.is_empty(),
        "expected at least one client with control mode active"
    );

    let ctrl_client = clients
        .iter()
        .find(|c| return c.control)
        .expect("expected control mode client");

    assert!(!ctrl_client.name.as_str().is_empty());
    assert_eq!(ctrl_client.session_id.as_ref(), Some(sess.id()));

    let client_handle = ctrl_client.handle(server.server().clone()).unwrap();
    assert_eq!(client_handle.name(), &ctrl_client.name);

    conn.close().unwrap();
}
