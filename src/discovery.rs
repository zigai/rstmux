//! Discovery of local tmux sockets and verified servers.

use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::thread;

use rustix::event::PollFlags;
use rustix::fs::{CWD, Dir, Mode, OFlags, openat};
use rustix::io::Errno;
use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with, sockopt,
};
use rustix::process::getuid;

use crate::config::{Config, Socket};
use crate::error::{Error, Result};
use crate::executor::OperationBudget;
use crate::server::{Server, ServerIdentity};

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
    mtime: i64,
    mtime_nsec: i64,
    ctime: i64,
    ctime_nsec: i64,
}

impl FileIdentity {
    fn of(metadata: &Metadata) -> Self {
        return Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            mtime: metadata.mtime(),
            mtime_nsec: metadata.mtime_nsec(),
            ctime: metadata.ctime(),
            ctime_nsec: metadata.ctime_nsec(),
        };
    }
}

#[derive(Clone)]
struct Candidate {
    path: PathBuf,
    identity: FileIdentity,
    directory: FileIdentity,
}

#[derive(Clone)]
enum CachedResult {
    Refused,
    Verified(ServerIdentity),
}

struct CacheEntry {
    path: PathBuf,
    identity: FileIdentity,
    config: Config,
    binary: FileIdentity,
    result: CachedResult,
}

static CACHE: LazyLock<Mutex<Vec<CacheEntry>>> = LazyLock::new(|| return Mutex::new(Vec::new()));

fn cache() -> &'static Mutex<Vec<CacheEntry>> {
    return &CACHE;
}

fn socket_identity(path: &Path) -> Option<FileIdentity> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_socket() || metadata.uid() != getuid().as_raw() {
        return None;
    }
    return Some(FileIdentity::of(&metadata));
}

fn candidate_unchanged(candidate: &Candidate) -> bool {
    let Some(directory) = candidate.path.parent() else {
        return false;
    };
    let Ok(metadata) = fs::symlink_metadata(directory) else {
        return false;
    };
    return metadata.file_type().is_dir()
        && FileIdentity::of(&metadata) == candidate.directory
        && socket_identity(&candidate.path) == Some(candidate.identity);
}

fn resolve_env_socket_dir(
    env_map: &HashMap<OsString, OsString>,
    key: &str,
    dirname: &str,
    cwd: &Path,
) -> Option<PathBuf> {
    let value = env_map
        .get(OsStr::new(key))
        .filter(|value| return !value.is_empty())?;
    let path = PathBuf::from(value);
    let base = if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    };
    return Some(base.join(dirname));
}

fn socket_dirs(explicit_env: Option<&HashMap<OsString, OsString>>, cwd: &Path) -> Vec<PathBuf> {
    let uid = getuid().as_raw();
    let dirname = format!("tmux-{uid}");
    let mut dirs = Vec::new();

    if let Some(env_map) = explicit_env {
        if let Some(tmux_dir) = resolve_env_socket_dir(env_map, "TMUX_TMPDIR", &dirname, cwd) {
            dirs.push(tmux_dir);
            return dirs;
        }
        if let Some(tmp_dir) = resolve_env_socket_dir(env_map, "TMPDIR", &dirname, cwd) {
            dirs.push(tmp_dir);
        }
        let default_dir = PathBuf::from("/tmp").join(&dirname);

        if !dirs.contains(&default_dir) {
            dirs.push(default_dir);
        }
        return dirs;
    }

    let ambient: HashMap<OsString, OsString> = env::vars_os().collect();

    if let Some(tmux_dir) = resolve_env_socket_dir(&ambient, "TMUX_TMPDIR", &dirname, cwd) {
        dirs.push(tmux_dir);
    }

    let tmp_dir = resolve_env_socket_dir(&ambient, "TMPDIR", &dirname, cwd)
        .unwrap_or_else(|| return PathBuf::from("/tmp").join(&dirname));
    if !dirs.contains(&tmp_dir) {
        dirs.push(tmp_dir);
    }

    let default_dir = PathBuf::from("/tmp").join(&dirname);

    if !dirs.contains(&default_dir) {
        dirs.push(default_dir);
    }
    return dirs;
}

fn candidates(explicit_env: Option<&HashMap<OsString, OsString>>, cwd: &Path) -> Vec<Candidate> {
    let mut paths = HashSet::new();
    let mut result = Vec::new();

    for dir in socket_dirs(explicit_env, cwd) {
        if !paths.insert(dir.clone()) {
            continue;
        }
        // NOFOLLOW prevents the tmux-UID directory itself from being a symlink.
        let Ok(fd) = openat(
            CWD,
            &dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            continue;
        };
        let directory = fs::File::from(fd);
        let Ok(metadata) = directory.metadata() else {
            continue;
        };
        let directory_identity = FileIdentity::of(&metadata);
        let Ok(entries) = Dir::read_from(&directory) else {
            continue;
        };

        for entry in entries.flatten() {
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            let path = dir.join(name);
            if let Some(identity) = socket_identity(&path) {
                let candidate = Candidate {
                    path,
                    identity,
                    directory: directory_identity,
                };
                if candidate_unchanged(&candidate) {
                    result.push(candidate);
                }
            }
        }
    }

    result.sort_unstable_by(|left, right| {
        return left
            .path
            .as_os_str()
            .as_bytes()
            .cmp(right.path.as_os_str().as_bytes());
    });
    result.dedup_by(|left, right| return left.path == right.path);
    return result;
}

/// Returns locally owned socket paths in the standard tmux temporary directories.
///
/// # Errors
/// Returns an error when the current directory cannot be resolved.
pub fn discover_sockets() -> Result<Vec<PathBuf>> {
    let cwd = env::current_dir().map_err(Error::Io)?;
    return Ok(candidates(None, &cwd)
        .into_iter()
        .map(|candidate| return candidate.path)
        .collect());
}

enum Dial {
    Connected,
    Refused,
    Other,
}

fn dial(path: &Path, budget: &OperationBudget) -> Dial {
    if budget.remaining().is_err() {
        return Dial::Other;
    }
    let Ok(addr) = SocketAddrUnix::new(path) else {
        return Dial::Other;
    };
    let Ok(fd) = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    ) else {
        return Dial::Other;
    };

    match connect(&fd, &addr) {
        Ok(()) => return Dial::Connected,
        Err(Errno::CONNREFUSED) => return Dial::Refused,
        Err(Errno::INPROGRESS) => {
            if budget
                .wait_for_io(&[Some((fd.as_fd(), PollFlags::OUT))])
                .is_err()
            {
                return Dial::Other;
            }
            match sockopt::socket_error(&fd) {
                Ok(Ok(())) => return Dial::Connected,
                Ok(Err(Errno::CONNREFUSED)) => return Dial::Refused,
                _ => return Dial::Other,
            }
        }
        _ => return Dial::Other,
    }
}

fn inspect(
    candidate: &Candidate,
    config: &Config,
    binary: FileIdentity,
    budget: &OperationBudget,
) -> Option<Server> {
    if !candidate_unchanged(candidate) {
        return None;
    }
    let cached = {
        let entries = cache()
            .lock()
            .unwrap_or_else(|poisoned| return poisoned.into_inner());
        entries
            .iter()
            .find(|entry| {
                return entry.path == candidate.path
                    && entry.identity == candidate.identity
                    && entry.config == *config
                    && entry.binary == binary;
            })
            .map(|entry| return entry.result.clone())
    };
    if matches!(cached, Some(CachedResult::Refused)) {
        return None;
    }
    let result = dial(&candidate.path, budget);

    if !candidate_unchanged(candidate) {
        return None;
    }
    match result {
        Dial::Other => return None,
        Dial::Refused => {
            let mut entries = cache()
                .lock()
                .unwrap_or_else(|poisoned| return poisoned.into_inner());
            entries.retain(|entry| return entry.path != candidate.path || entry.config != *config);
            entries.push(CacheEntry {
                path: candidate.path.clone(),
                identity: candidate.identity,
                config: config.clone(),
                binary,
                result: CachedResult::Refused,
            });
            return None;
        }
        Dial::Connected => {}
    }

    let mut config_for_socket = config.clone();
    config_for_socket.socket = Some(Socket::Path(candidate.path.clone()));
    let server = Server::new(config_for_socket).ok()?;
    let identity = match cached {
        Some(CachedResult::Verified(identity)) => identity,
        _ => server.probe_budget(budget).ok()?.identity,
    };

    if !candidate_unchanged(candidate) {
        return None;
    }
    if identity.socket_path != candidate.path {
        return None;
    }
    let mut entries = cache()
        .lock()
        .unwrap_or_else(|poisoned| return poisoned.into_inner());
    entries.retain(|entry| return entry.path != candidate.path || entry.config != *config);
    entries.push(CacheEntry {
        path: candidate.path.clone(),
        identity: candidate.identity,
        config: config.clone(),
        binary,
        result: CachedResult::Verified(identity.clone()),
    });
    drop(entries);

    return Some(server.with_bound_identity(identity));
}

/// Finds reachable, verified tmux servers using the supplied frozen configuration.
///
/// Unreachable sockets and non-tmux servers are omitted. Discovery never starts a daemon.
///
/// # Errors
/// Returns an error if the configuration, executable, or operation budget is invalid.
pub fn discover_servers(config: Config) -> Result<Vec<Server>> {
    let explicit_env = config.env.clone();
    let base = Server::new(config)?;
    let config = base.frozen_config().clone();
    let budget = OperationBudget::new(config.limits)?;
    let binary = FileIdentity::of(&fs::metadata(&config.binary).map_err(Error::Io)?);
    let cwd = config
        .dir
        .as_deref()
        .ok_or_else(|| return Error::InvalidArgument("missing frozen working directory".into()))?;
    let candidates = candidates(explicit_env.as_ref(), cwd);
    let present: HashSet<_> = candidates
        .iter()
        .map(|candidate| return &candidate.path)
        .collect();
    cache()
        .lock()
        .unwrap_or_else(|poisoned| return poisoned.into_inner())
        .retain(|entry| return present.contains(&entry.path));
    let count = candidates.len().min(8).min(config.limits.concurrent.max(1));
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..count {
            scope.spawn(|| {
                loop {
                    if budget.remaining().is_err() {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(candidate) = candidates.get(index) else {
                        break;
                    };
                    if let Some(server) = inspect(candidate, &config, binary, &budget) {
                        results
                            .lock()
                            .unwrap_or_else(|poisoned| return poisoned.into_inner())
                            .push((index, server));
                    }
                }
            });
        }
    });
    let mut results = results
        .into_inner()
        .unwrap_or_else(|poisoned| return poisoned.into_inner());
    results.sort_unstable_by_key(|(index, _)| return *index);

    return Ok(results
        .into_iter()
        .map(|(_, server)| return server)
        .collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_dirs_uses_config_env_and_dir_without_fallback() {
        let uid_dir = format!("tmux-{}", getuid().as_raw());
        let base = Path::new("/work/base");
        let env_map = HashMap::from([
            (OsString::from("TMUX_TMPDIR"), OsString::from("rel-tmp")),
            (OsString::from("TMPDIR"), OsString::from("/ignored-tmp")),
        ]);

        let dirs = socket_dirs(Some(&env_map), base);
        assert_eq!(dirs, vec![base.join("rel-tmp").join(&uid_dir)]);

        let tmp_only = HashMap::from([(OsString::from("TMPDIR"), OsString::from("rel-other"))]);
        let dirs = socket_dirs(Some(&tmp_only), base);
        assert_eq!(
            dirs,
            vec![
                base.join("rel-other").join(&uid_dir),
                PathBuf::from("/tmp").join(&uid_dir),
            ]
        );
    }
}
