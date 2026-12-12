//! Unit tests covering tmux configuration options, socket name/path validation,
//! terminal features, resource limits, endpoint resolution, and base argument flag emission.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rstmux::config::{
    Config, DEFAULT_COMMAND_TIMEOUT, DEFAULT_CONCURRENT, DEFAULT_INPUT_BYTES, DEFAULT_OUTPUT_BYTES,
    Endpoint, Limits, LogLevel, Socket, StartPolicy, Utf8Mode,
};
use rstmux::error::Error;
use rstmux::server::Server;

/// Tests default values for all fields in Config.
#[test]
fn test_config_default_values() {
    let cfg = Config::default();

    assert_eq!(cfg.binary, PathBuf::from("tmux"));
    assert!(cfg.socket.is_none());
    assert!(cfg.config_file.is_none());
    assert!(cfg.env.is_none());
    assert!(cfg.dir.is_none());
    assert_eq!(cfg.utf8, Utf8Mode::Default);
    assert!(!cfg.colors_256);
    assert!(cfg.terminal_features.is_empty());
    assert_eq!(cfg.log_level, LogLevel::None);
    assert!(!cfg.login_shell);
    assert_eq!(cfg.limits, Limits::default());

    assert!(cfg.validate().is_ok());
}

/// Tests that default limit constants match expected values.
#[test]
fn test_config_limits_constants() {
    assert_eq!(DEFAULT_COMMAND_TIMEOUT, Duration::from_secs(5));
    assert_eq!(DEFAULT_OUTPUT_BYTES, 4 * 1024 * 1024);
    assert_eq!(DEFAULT_INPUT_BYTES, 1024 * 1024);
    assert_eq!(DEFAULT_CONCURRENT, 8);

    let limits = Limits::default();
    assert_eq!(limits.command_timeout, DEFAULT_COMMAND_TIMEOUT);
    assert_eq!(limits.output_bytes, DEFAULT_OUTPUT_BYTES);
    assert_eq!(limits.input_bytes, DEFAULT_INPUT_BYTES);
    assert_eq!(limits.concurrent, DEFAULT_CONCURRENT);
}

/// Tests that valid socket names pass configuration validation.
#[test]
fn test_config_socket_name_validation_valid() {
    for name in &["default", "work", "my-sock", "custom_42", "session.name"] {
        let cfg = Config::new().socket_name(*name);
        assert!(
            cfg.validate().is_ok(),
            "expected valid socket name {name:?} to pass validation"
        );
    }
}

/// Tests that an empty socket name is rejected.
#[test]
fn test_config_socket_name_validation_empty() {
    let cfg = Config::new().socket_name("");
    assert!(cfg.validate().is_err());
}

/// Tests that socket names containing path separators or traversal components are rejected.
#[test]
fn test_config_socket_name_validation_path_traversal() {
    let invalid_names = [".", "..", "../escape", "foo/bar", "/tmp/sock", "a/b/c"];

    for name in &invalid_names {
        let cfg = Config::new().socket_name(*name);
        assert!(
            cfg.validate().is_err(),
            "expected path traversal socket name {name:?} to be rejected"
        );
    }
}

/// Tests that socket names containing embedded NUL bytes are rejected.
#[test]
fn test_config_socket_name_validation_nul_byte() {
    let cfg = Config::new().socket_name("bad\0name");
    assert!(cfg.validate().is_err());

    let cfg_bare_nul = Config::new().socket_name("\0");
    assert!(cfg_bare_nul.validate().is_err());
}

/// Tests that socket path and socket name are mutually exclusive via the Socket enum.
#[test]
fn test_config_socket_path_and_name_mutual_exclusion() {
    let cfg1 = Config::new()
        .socket_name("custom")
        .socket_path("/tmp/custom.sock");
    assert_eq!(
        cfg1.socket,
        Some(Socket::Path(PathBuf::from("/tmp/custom.sock")))
    );

    let cfg2 = Config::new()
        .socket_path("/tmp/custom.sock")
        .socket_name("custom");
    assert_eq!(cfg2.socket, Some(Socket::Name("custom".to_string())));
}

/// Tests that socket paths containing embedded NUL bytes are rejected.
#[test]
fn test_config_socket_path_nul_byte_rejection() {
    let cfg = Config::new().socket_path("/tmp/bad\0path.sock");
    assert!(cfg.validate().is_err());
}

/// Tests that config file paths containing embedded NUL bytes are rejected.
#[test]
fn test_config_file_nul_byte_rejection() {
    let cfg = Config::new().config_file("/tmp/bad\0tmux.conf");
    assert!(cfg.validate().is_err());
}

/// Tests that valid terminal feature tokens pass validation.
#[test]
fn test_config_terminal_features_valid() {
    let features = vec![
        "256".to_string(),
        "RGB".to_string(),
        "bidi".to_string(),
        "clipboard".to_string(),
    ];
    let cfg = Config::new().terminal_features(features);
    assert!(cfg.validate().is_ok());
}

/// Tests that terminal features with invalid characters (comma, space, newline, NUL, empty) are rejected.
#[test]
fn test_config_terminal_features_invalid() {
    let bad_feature_sets = [
        vec!["".to_string()],
        vec![" ".to_string()],
        vec!["RGB 256".to_string()],
        vec!["has,comma".to_string()],
        vec!["has\nnewline".to_string()],
        vec!["has\rreturn".to_string()],
        vec!["has\0nul".to_string()],
    ];

    for bad in &bad_feature_sets {
        let cfg = Config::new().terminal_features(bad.clone());
        assert!(
            cfg.validate().is_err(),
            "expected terminal features {bad:?} to be rejected"
        );
    }
}

/// Tests that setting `socket_name` through the builder clears any previously set `socket_path`.
#[test]
fn test_config_builder_socket_name_clears_path() {
    let cfg = Config::new()
        .socket_path("/tmp/custom.sock")
        .socket_name("mysock");

    assert_eq!(cfg.socket, Some(Socket::Name("mysock".to_string())));
    assert!(cfg.validate().is_ok());
}

/// Tests that setting `socket_path` through the builder clears any previously set `socket_name`.
#[test]
fn test_config_builder_socket_path_clears_name() {
    let cfg = Config::new()
        .socket_name("mysock")
        .socket_path("/tmp/custom.sock");

    assert_eq!(
        cfg.socket,
        Some(Socket::Path(PathBuf::from("/tmp/custom.sock")))
    );
    assert!(cfg.validate().is_ok());
}

/// Tests chaining all builder methods on Config.
#[test]
fn test_config_builder_all_setters() {
    let limits = Limits {
        command_timeout: Duration::from_secs(10),
        output_bytes: 8 * 1024 * 1024,
        input_bytes: 2 * 1024 * 1024,
        concurrent: 16,
    };

    let cfg = Config::new()
        .socket_name("custom")
        .config_file("/etc/tmux.conf")
        .dir("/tmp")
        .limits(limits)
        .colors_256(true)
        .utf8(Utf8Mode::Force)
        .log_level(LogLevel::Debug)
        .terminal_features(vec!["256".to_string(), "RGB".to_string()]);

    assert_eq!(cfg.socket, Some(Socket::Name("custom".to_string())));
    assert_eq!(
        cfg.config_file.as_deref(),
        Some(Path::new("/etc/tmux.conf"))
    );
    assert_eq!(cfg.dir.as_deref(), Some(Path::new("/tmp")));
    assert_eq!(cfg.limits, limits);
    assert!(cfg.colors_256);
    assert_eq!(cfg.utf8, Utf8Mode::Force);
    assert_eq!(cfg.log_level, LogLevel::Debug);
    assert_eq!(cfg.terminal_features, vec!["256", "RGB"]);
    assert!(cfg.validate().is_ok());
}

/// Tests Endpoint Display formatting when an explicit `socket_path` is configured.
#[test]
fn test_endpoint_display_explicit_socket_path() {
    let ep = Endpoint {
        socket: Some(Socket::Path(PathBuf::from("/var/run/tmux.sock"))),
        temp_dir: PathBuf::from("/tmp"),
        uid: 1000,
    };

    assert_eq!(format!("{ep}"), "/var/run/tmux.sock");
}

/// Tests Endpoint Display formatting when a named socket is configured.
#[test]
fn test_endpoint_display_named_socket() {
    let ep = Endpoint {
        socket: Some(Socket::Name("work".to_string())),
        temp_dir: PathBuf::from("/tmp"),
        uid: 1000,
    };

    assert_eq!(format!("{ep}"), "/tmp/tmux-1000/work");
}

/// Tests Endpoint Display formatting when using the default socket.
#[test]
fn test_endpoint_display_default_socket() {
    let ep = Endpoint {
        socket: None,
        temp_dir: PathBuf::from("/tmp"),
        uid: 1000,
    };

    assert_eq!(format!("{ep}"), "/tmp/tmux-1000/default");
}

/// Tests base argument flag emission based on configuration options.
#[test]
fn test_server_base_args_flag_emission() {
    let mut cfg = Config::new();
    cfg.socket = Some(Socket::Name("custom".to_string()));
    cfg.config_file = Some(PathBuf::from("/path/to/tmux.conf"));
    cfg.utf8 = Utf8Mode::Force;
    cfg.colors_256 = true;
    cfg.login_shell = true;
    cfg.log_level = LogLevel::Debug;
    cfg.terminal_features = vec!["256".to_string(), "RGB".to_string()];

    let server = Server::new(cfg).unwrap();

    // StartPolicy::ExistingOnly includes -N
    let args_no_start = server.base_args(StartPolicy::ExistingOnly);
    let expected_no_start = [
        "-u",
        "-2",
        "-l",
        "-vv",
        "-T",
        "256,RGB",
        "-N",
        "-L",
        "custom",
        "-f",
        "/path/to/tmux.conf",
    ];
    assert_eq!(args_no_start, expected_no_start);

    // StartPolicy::AllowStart omits -N
    let args_start = server.base_args(StartPolicy::AllowStart);
    assert!(!args_start.contains(&"-N".into()));
}

/// Tests that `UTF8Mode::Omit` suppresses -u and `LogLevel::Verbose` emits -v.
#[test]
fn test_server_base_args_utf8_omit_and_verbose() {
    let mut cfg = Config::new();
    cfg.socket = Some(Socket::Name("sock".to_string()));
    cfg.utf8 = Utf8Mode::Omit;
    cfg.log_level = LogLevel::Verbose;

    let server = Server::new(cfg).unwrap();
    let args = server.base_args(StartPolicy::AllowStart);

    assert!(!args.contains(&"-u".into()));
    assert!(args.contains(&"-v".into()));
    assert!(!args.contains(&"-vv".into()));
}

/// Tests endpoint resolution from process environment variables (TMUX and `TMUX_TMPDIR`).
#[test]
fn test_server_endpoint_resolution_from_env() {
    // 1. TMUX in env resolves socket_path
    let mut cfg = Config::new();
    cfg.env = Some(HashMap::from([(
        "TMUX".into(),
        "/tmp/from-env.sock,123,0".into(),
    )]));
    let endpoint = rstmux::resolve_endpoint(&cfg).unwrap();
    assert_eq!(
        endpoint.socket,
        Some(Socket::Path(PathBuf::from("/tmp/from-env.sock")))
    );

    // 2. Explicit socket_path overrides TMUX in env
    let mut cfg_override = Config::new();
    cfg_override.socket = Some(Socket::Path(PathBuf::from("/tmp/explicit.sock")));
    cfg_override.env = Some(HashMap::from([(
        "TMUX".into(),
        "/tmp/from-env.sock,123,0".into(),
    )]));
    let endpoint_override = rstmux::resolve_endpoint(&cfg_override).unwrap();
    assert_eq!(
        endpoint_override.socket,
        Some(Socket::Path(PathBuf::from("/tmp/explicit.sock")))
    );

    // 3. TMUX_TMPDIR in env overrides default temp dir
    let mut cfg_tmpdir = Config::new();
    cfg_tmpdir.socket = Some(Socket::Name("work".to_string()));
    cfg_tmpdir.env = Some(HashMap::from([(
        "TMUX_TMPDIR".into(),
        "/var/run/tmux".into(),
    )]));
    let endpoint_tmpdir = rstmux::resolve_endpoint(&cfg_tmpdir).unwrap();
    assert_eq!(endpoint_tmpdir.temp_dir, PathBuf::from("/var/run/tmux"));
}

#[test]
fn endpoint_resolution_uses_only_the_configured_environment() {
    let empty = Config::new().env(HashMap::new());
    let endpoint = rstmux::resolve_endpoint(&empty).unwrap();
    assert_eq!(endpoint.socket, Some(Socket::Name("default".to_string())));
    assert_eq!(endpoint.temp_dir, PathBuf::from("/tmp"));

    for (value, expected) in [
        ("/tmp/a,b/socket,1", "/tmp/a,b/socket"),
        ("/tmp/a,b/socket,1,7", "/tmp/a,b/socket"),
    ] {
        let config = Config::new().env(HashMap::from([("TMUX".into(), value.into())]));
        assert_eq!(
            rstmux::resolve_endpoint(&config).unwrap().socket_path(),
            PathBuf::from(expected)
        );
    }

    let malformed = Config::new().env(HashMap::from([("TMUX".into(), "relative,1".into())]));
    assert!(rstmux::resolve_endpoint(&malformed).is_err());
}

/// Tests that `Server::new` performs pure validation and immediately rejects invalid configurations.
#[test]
fn test_server_new_validation_purity() {
    let mut bad_cfg = Config::new();
    bad_cfg.socket = Some(Socket::Name("../escape".to_string()));
    let res = Server::new(bad_cfg);
    assert!(res.is_err());
}

/// Tests `StartPolicy` enum variants and default value.
#[test]
fn test_start_policy_variants() {
    assert_eq!(StartPolicy::default(), StartPolicy::AllowStart);
    assert_ne!(StartPolicy::AllowStart, StartPolicy::ExistingOnly);
}

/// Tests that configuration validation error is specifically `Error::InvalidArgument`.
#[test]
fn test_config_validation_error_type() {
    let cfg = Config::new().socket_name("");
    match cfg.validate() {
        Err(Error::InvalidArgument(msg)) => {
            assert!(msg.contains("invalid socket name"));
        }
        other => panic!("expected Error::InvalidArgument, got {other:?}"),
    }
}

#[test]
fn nul_binary_dir_and_nonsensical_limits_are_rejected() {
    for bad in [
        Config::new().binary("tm\0ux"),
        Config::new().dir("/tmp/\0x"),
        Config::new().limits(Limits {
            concurrent: (1 << 20) + 1,
            ..Limits::default()
        }),
    ] {
        assert!(
            matches!(Server::new(bad), Err(Error::InvalidArgument(_))),
            "expected InvalidArgument"
        );
    }

    if let Ok(too_big) = usize::try_from((1_u64 << 40) + 1) {
        for bad in [
            Config::new().limits(Limits {
                output_bytes: too_big,
                ..Limits::default()
            }),
            Config::new().limits(Limits {
                input_bytes: too_big,
                ..Limits::default()
            }),
        ] {
            assert!(matches!(Server::new(bad), Err(Error::InvalidArgument(_))));
        }
    }

    let endpoint_bad = Config::new()
        .socket_name("s")
        .dir("/tmp/\0x")
        .env(HashMap::from([("TMUX_TMPDIR".into(), "rel".into())]));
    assert!(matches!(
        rstmux::resolve_endpoint(&endpoint_bad),
        Err(Error::InvalidArgument(_))
    ));
}
