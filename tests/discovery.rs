//! Socket and server discovery at the filesystem and subprocess boundaries.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use rstmux::{Command, Config, NewSessionOptions, Program, Server, discover_servers};
use rustix::process::getuid;
use tempfile::TempDir;

fn test_dir() -> io::Result<TempDir> {
    let root = match env::var_os("XDG_CACHE_HOME") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env::var_os("HOME").ok_or_else(|| {
            return io::Error::new(io::ErrorKind::NotFound, "HOME is not set");
        })?)
        .join(".cache"),
    }
    .join("rstmux-tests");
    fs::create_dir_all(&root)?;
    return TempDir::new_in(root);
}

fn configuration(root: &Path) -> io::Result<Config> {
    let mut env = HashMap::new();
    for key in ["PATH", "SHELL", "TERM", "LC_ALL"] {
        if let Some(value) = env::var_os(key) {
            env.insert(key.into(), value);
        }
    }
    env.insert("HOME".into(), root.as_os_str().to_owned());
    env.insert("TMUX_TMPDIR".into(), root.as_os_str().to_owned());
    let config_file = root.join("tmux.conf");
    fs::write(&config_file, b"")?;

    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());

    return Ok(Config::new()
        .binary(binary)
        .env(env)
        .config_file(config_file));
}

fn socket_directory(root: &Path) -> PathBuf {
    return root.join(format!("tmux-{}", getuid().as_raw()));
}

#[test]
fn discovers_owned_live_server_and_ignores_stale_and_symlink_sockets() {
    let dir = test_dir().unwrap();
    let socket_dir = socket_directory(dir.path());
    fs::create_dir_all(&socket_dir).unwrap();
    fs::set_permissions(&socket_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let stale = socket_dir.join("stale");
    drop(UnixListener::bind(&stale).unwrap());

    let server = Server::new(configuration(dir.path()).unwrap().socket_name("live")).unwrap();
    server
        .new_session(
            NewSessionOptions::default()
                .name("discovery")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let second = Server::new(configuration(dir.path()).unwrap().socket_name("alpha")).unwrap();
    second
        .new_session(
            NewSessionOptions::default()
                .name("discovery")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let live = socket_dir.join("live");
    symlink(&live, socket_dir.join("alias")).unwrap();

    let found = discover_servers(configuration(dir.path()).unwrap()).unwrap();
    let paths: Vec<_> = found
        .iter()
        .map(|server| return server.endpoint().socket_path())
        .filter(|path| return path.starts_with(&socket_dir))
        .collect();
    assert_eq!(paths, vec![socket_dir.join("alpha"), live.clone()]);
    assert!(
        found
            .iter()
            .find(|server| return server.endpoint().socket_path() == live)
            .unwrap()
            .probe()
            .is_ok()
    );
    server.run(&Command::new("kill-server").unwrap()).unwrap();

    second.run(&Command::new("kill-server").unwrap()).unwrap();
}

#[test]
fn stale_socket_does_not_invoke_the_configured_executable() {
    let dir = test_dir().unwrap();
    let socket_dir = socket_directory(dir.path());
    fs::create_dir_all(&socket_dir).unwrap();
    let stale = socket_dir.join("stale");
    drop(UnixListener::bind(&stale).unwrap());

    let marker = dir.path().join("executed");
    let binary = dir.path().join("probe");
    fs::write(
        &binary,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\nexit 1\n",
            marker.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let config = configuration(dir.path()).unwrap().binary(binary);

    let found = discover_servers(config).unwrap();
    assert!(
        !found
            .iter()
            .any(|server| return server.endpoint().socket_path() == stale)
    );
    let invocations = fs::read_to_string(marker).unwrap_or_default();
    assert!(
        !invocations
            .lines()
            .any(|arg| return arg == stale.to_str().unwrap())
    );
}

#[test]
fn replacement_socket_invalidates_a_cached_refusal() {
    let dir = test_dir().unwrap();
    let socket_dir = socket_directory(dir.path());
    fs::create_dir_all(&socket_dir).unwrap();
    fs::set_permissions(&socket_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let socket = socket_dir.join("replace");
    drop(UnixListener::bind(&socket).unwrap());

    let config = configuration(dir.path()).unwrap();
    assert!(
        !discover_servers(config.clone())
            .unwrap()
            .iter()
            .any(|server| return server.endpoint().socket_path() == socket)
    );
    fs::remove_file(&socket).unwrap();

    let server = Server::new(config.clone().socket_name("replace")).unwrap();
    server
        .new_session(
            NewSessionOptions::default()
                .name("discovery")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();
    assert!(
        discover_servers(config)
            .unwrap()
            .iter()
            .any(|server| return server.endpoint().socket_path() == socket)
    );
    server.run(&Command::new("kill-server").unwrap()).unwrap();
}

#[test]
fn transient_probe_failure_does_not_hide_a_live_server() {
    let dir = test_dir().unwrap();
    let socket_dir = socket_directory(dir.path());
    fs::create_dir_all(&socket_dir).unwrap();
    fs::set_permissions(&socket_dir, fs::Permissions::from_mode(0o700)).unwrap();

    let base = configuration(dir.path()).unwrap();
    let server = Server::new(base.clone().socket_name("live")).unwrap();
    server
        .new_session(
            NewSessionOptions::default()
                .name("discovery")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let socket = socket_dir.join("live");
    let ready = dir.path().join("ready");
    let binary = dir.path().join("probe");
    let actual = base.binary.clone();
    fs::write(
        &binary,
        format!(
            "#!/bin/sh\n[ -e '{}' ] || exit 1\nexec '{}' \"$@\"\n",
            ready.display(),
            actual.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let config = base.binary(binary);

    assert!(
        !discover_servers(config.clone())
            .unwrap()
            .iter()
            .any(|entry| return entry.endpoint().socket_path() == socket)
    );
    fs::write(ready, b"ready").unwrap();
    assert!(
        discover_servers(config)
            .unwrap()
            .iter()
            .any(|entry| return entry.endpoint().socket_path() == socket)
    );
    server.run(&Command::new("kill-server").unwrap()).unwrap();
}

#[test]
fn invalid_configuration_is_not_treated_as_an_empty_scan() {
    let config = Config::new().socket_path("relative/socket");
    assert!(discover_servers(config).is_err());
}

#[test]
fn discover_servers_uses_relative_config_env_tmpdir_and_excludes_others() {
    let dir = test_dir().unwrap();
    let sub = dir.path().join("custom-tmp");
    fs::create_dir_all(&sub).unwrap();

    let other = dir.path().join("other-tmp");
    fs::create_dir_all(&other).unwrap();

    let mut env_sub = HashMap::new();
    for key in ["PATH", "SHELL", "TERM", "LC_ALL"] {
        if let Some(value) = env::var_os(key) {
            env_sub.insert(key.into(), value);
        }
    }
    env_sub.insert("HOME".into(), dir.path().as_os_str().to_owned());
    env_sub.insert("TMUX_TMPDIR".into(), "custom-tmp".into());
    env_sub.insert("TMPDIR".into(), other.as_os_str().to_owned());

    let config_file = dir.path().join("tmux.conf");
    fs::write(&config_file, b"").unwrap();
    let binary = env::var_os("TMUX_TEST_BINARY").unwrap_or_else(|| return "tmux".into());
    let cfg = Config::new()
        .binary(&binary)
        .dir(dir.path())
        .env(env_sub)
        .config_file(&config_file);

    let server = Server::new(cfg.clone().socket_name("rel-probe")).unwrap();
    server
        .new_session(
            NewSessionOptions::default()
                .name("p")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let other_cfg = configuration(&other).unwrap().socket_name("unrelated");
    let other_server = Server::new(other_cfg).unwrap();
    other_server
        .new_session(
            NewSessionOptions::default()
                .name("o")
                .program(Program::exec("/bin/sh")),
        )
        .unwrap();

    let found = discover_servers(cfg).unwrap();
    let paths: Vec<_> = found
        .iter()
        .map(|s| return s.endpoint().socket_path())
        .collect();
    assert_eq!(paths, vec![server.endpoint().socket_path()]);

    server.run(&Command::new("kill-server").unwrap()).unwrap();

    other_server
        .run(&Command::new("kill-server").unwrap())
        .unwrap();
}
