//! Process ownership evidence for private test fixtures.
//!
//! A PID is never authority to signal. Linux proofs bind a stable proc directory,
//! two matching observations, and a live pidfd; all later signals use that pidfd.

#[derive(Debug)]
pub(super) struct Sweep {
    pub(super) processes: Vec<OwnedProcess>,
    pub(super) complete: bool,
}

#[cfg(target_os = "linux")]
mod platform {
    use std::collections::HashMap;
    use std::fs::{self, File};
    use std::io::{self, Read};
    use std::os::fd::OwnedFd;
    use std::os::unix::fs::MetadataExt;
    use std::process;
    use std::time::Instant;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::fs::{Mode, OFlags, open, openat};
    use rustix::io::Errno;
    use rustix::process::{Pid, PidfdFlags, Signal, geteuid, pidfd_open, pidfd_send_signal};

    use super::Sweep;

    const TOKEN_KEY: &[u8] = b"TMUX_FIXTURE_ID=";
    const PROC_FILE_LIMIT: u64 = 16 * 1024 * 1024;

    #[derive(Debug)]
    pub(in crate::testing) struct OwnedProcess {
        pid: u32,
        // Retaining the descriptor, rather than reopening by PID, preserves authority
        // after exec/environment changes without ever targeting a reused PID.
        pidfd: OwnedFd,
    }

    impl OwnedProcess {
        pub(in crate::testing) fn pid(&self) -> u32 {
            return self.pid;
        }

        pub(in crate::testing) fn is_alive(&self) -> io::Result<bool> {
            return pidfd_alive(&self.pidfd);
        }

        pub(in crate::testing) fn kill(&self) -> io::Result<()> {
            match pidfd_send_signal(&self.pidfd, Signal::KILL) {
                Ok(()) | Err(Errno::SRCH) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct Evidence {
        uid: u32,
        start_ticks: u64,
    }

    #[derive(Debug)]
    pub(in crate::testing) struct Baseline {
        inaccessible: HashMap<u32, (File, Evidence)>,
    }

    fn open_proc(pid: u32) -> io::Result<File> {
        return Ok(File::from(open(
            format!("/proc/{pid}"),
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW,
            Mode::empty(),
        )?));
    }

    fn incarnation(directory: &File) -> io::Result<Evidence> {
        let uid = effective_uid(&read_at(directory, "status")?)?;
        let start_ticks = start_ticks(&read_at(directory, "stat")?)?;
        return Ok(Evidence { uid, start_ticks });
    }

    impl Baseline {
        pub(in crate::testing) fn snapshot() -> io::Result<Self> {
            let mut inaccessible = HashMap::new();
            for entry in fs::read_dir("/proc")? {
                let entry = entry?;
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| return name.parse::<u32>().ok())
                else {
                    continue;
                };
                let Ok(directory) = open_proc(pid) else {
                    continue;
                };
                let Ok(before) = incarnation(&directory) else {
                    continue;
                };

                if before.uid != geteuid().as_raw() || read_at(&directory, "environ").is_ok() {
                    continue;
                }
                // Retain the original proc inode only if both observations refer
                // to the same process, before any fixture token is generated.
                if matches!(&incarnation(&directory), Ok(after) if after == &before) {
                    inaccessible.insert(pid, (directory, before));
                }
            }

            return Ok(Self { inaccessible });
        }

        fn excludes(&self, pid: u32) -> bool {
            let Some((original, expected)) = self.inaccessible.get(&pid) else {
                return false;
            };
            let Ok(current) = open_proc(pid) else {
                return false;
            };
            let (Ok(old_metadata), Ok(new_metadata)) = (original.metadata(), current.metadata())
            else {
                return false;
            };
            if old_metadata.dev() != new_metadata.dev() || old_metadata.ino() != new_metadata.ino()
            {
                return false;
            }
            return matches!(&incarnation(original), Ok(current) if current == expected)
                && matches!(&incarnation(&current), Ok(actual) if actual == expected);
        }
    }

    fn invalid(message: &'static str) -> io::Error {
        return io::Error::new(io::ErrorKind::InvalidData, message);
    }

    fn valid_token(token: &str) -> io::Result<()> {
        if token.is_empty() || token.as_bytes().contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid fixture ownership token",
            ));
        }
        return Ok(());
    }

    fn vanished(error: &io::Error) -> bool {
        return error.kind() == io::ErrorKind::NotFound
            || error.raw_os_error() == Some(Errno::SRCH.raw_os_error());
    }

    fn read_at(directory: &File, name: &str) -> io::Result<Vec<u8>> {
        let fd = openat(
            directory,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
        let mut bytes = Vec::new();
        File::from(fd)
            .take(PROC_FILE_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > PROC_FILE_LIMIT {
            return Err(invalid("fixture process evidence exceeds limit"));
        }
        return Ok(bytes);
    }

    fn decimal(bytes: &[u8]) -> io::Result<u64> {
        if bytes.is_empty() {
            return Err(invalid("empty process evidence number"));
        }
        return bytes.iter().try_fold(0_u64, |number, byte| {
            if !byte.is_ascii_digit() {
                return Err(invalid("invalid process evidence number"));
            }
            return number
                .checked_mul(10)
                .and_then(|value| return value.checked_add(u64::from(byte - b'0')))
                .ok_or_else(|| return invalid("process evidence number overflow"));
        });
    }

    fn effective_uid(status: &[u8]) -> io::Result<u32> {
        let line = status
            .split(|byte| return *byte == b'\n')
            .find_map(|line| return line.strip_prefix(b"Uid:"))
            .ok_or_else(|| return invalid("missing process UID evidence"))?;
        let uid = line
            .split(u8::is_ascii_whitespace)
            .filter(|word| return !word.is_empty())
            .nth(1)
            .ok_or_else(|| return invalid("missing effective process UID"))?;
        return u32::try_from(decimal(uid)?)
            .map_err(|source| return io::Error::new(io::ErrorKind::InvalidData, source));
    }

    fn start_ticks(stat: &[u8]) -> io::Result<u64> {
        // comm can contain spaces, newlines and parentheses. The last closing
        // parenthesis precedes the state and the remaining numeric fields.
        let end = stat
            .iter()
            .rposition(|byte| return *byte == b')')
            .ok_or_else(|| return invalid("missing process stat comm"))?;
        let fields = stat
            .get(end + 1..)
            .ok_or_else(|| return invalid("invalid process stat"))?;
        let ticks = fields
            .split(u8::is_ascii_whitespace)
            .filter(|word| return !word.is_empty())
            .nth(19)
            .ok_or_else(|| return invalid("missing process start ticks"))?;
        return decimal(ticks);
    }

    fn exact_token(environment: &[u8], token: &str) -> io::Result<bool> {
        if !environment.is_empty() && environment.last() != Some(&0) {
            return Err(invalid("unterminated process environment evidence"));
        }
        let mut entries = environment
            .split(|byte| return *byte == 0)
            .filter_map(|entry| return entry.strip_prefix(TOKEN_KEY));
        let matches = entries.next() == Some(token.as_bytes());
        // Duplicate keys are ambiguous even if one of them matches.
        return Ok(matches && entries.next().is_none());
    }

    fn evidence(directory: &File, token: &str) -> io::Result<Option<Evidence>> {
        let uid = effective_uid(&read_at(directory, "status")?)?;
        if uid != geteuid().as_raw() {
            return Ok(None);
        }
        if !exact_token(&read_at(directory, "environ")?, token)? {
            return Ok(None);
        }
        return Ok(Some(Evidence {
            uid,
            start_ticks: start_ticks(&read_at(directory, "stat")?)?,
        }));
    }

    fn pidfd_alive(pidfd: &OwnedFd) -> io::Result<bool> {
        let mut descriptors = [PollFd::new(pidfd, PollFlags::IN)];
        match poll(
            &mut descriptors,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            }),
        ) {
            Ok(0) => return Ok(true),
            Ok(_) => {
                let events = descriptors[0].revents();
                if events.contains(PollFlags::NVAL) || events.contains(PollFlags::ERR) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "invalid ownership pidfd",
                    ));
                }
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
    }

    fn finish_acquisition(
        directory: &File,
        pid: u32,
        pidfd: OwnedFd,
        before: &Evidence,
        token: &str,
    ) -> io::Result<Option<OwnedProcess>> {
        if evidence(directory, token)?.as_ref() != Some(before) || !pidfd_alive(&pidfd)? {
            return Ok(None);
        }
        return Ok(Some(OwnedProcess { pid, pidfd }));
    }

    pub(in crate::testing) fn acquire(pid: u32, token: &str) -> io::Result<Option<OwnedProcess>> {
        valid_token(token)?;

        if pid <= 1 || pid == process::id() {
            return Ok(None);
        }
        let Some(native_pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
            return Ok(None);
        };
        let result = (|| {
            let directory = open_proc(pid)?;
            let Some(before) = evidence(&directory, token)? else {
                return Ok(None);
            };
            let pidfd = pidfd_open(native_pid, PidfdFlags::empty())?;
            // All reads remain relative to the original directory. If the task
            // exited and its number was recycled, the old proc inode cannot
            // supply matching evidence for the newly opened pidfd.
            return finish_acquisition(&directory, pid, pidfd, &before, token);
        })();
        match result {
            Err(error) if vanished(&error) => return Ok(None),
            other => return other,
        }
    }

    pub(in crate::testing) fn sweep(
        baseline: &Baseline,
        token: &str,
        deadline: Instant,
    ) -> io::Result<Sweep> {
        valid_token(token)?;

        let entries = fs::read_dir("/proc")?;
        let mut result = Sweep {
            processes: Vec::new(),
            complete: true,
        };

        for entry in entries {
            if Instant::now() >= deadline {
                result.complete = false;
                break;
            }
            let Ok(entry) = entry else {
                result.complete = false;
                continue;
            };
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| return name.parse::<u32>().ok())
            else {
                continue;
            };
            match acquire(pid, token) {
                Ok(Some(process)) => result.processes.push(process),
                Ok(None) => {}
                Err(_) if baseline.excludes(pid) => {}
                Err(_) => result.complete = false,
            }
        }

        if Instant::now() >= deadline {
            result.complete = false;
        }
        return Ok(result);
    }

    #[cfg(test)]
    mod tests {
        use std::env;
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::process::ExitStatusExt;
        use std::path::Path;
        use std::process::{self, Child, Command, Stdio};
        use std::time::Duration;

        use super::*;

        struct ChildGuard(Child);

        impl Drop for ChildGuard {
            fn drop(&mut self) {
                drop(self.0.stdin.take());
                // Best-effort reaping in the guard, including during test unwinding.
                drop(self.0.wait());
            }
        }

        fn child(token: &str) -> ChildGuard {
            return ChildGuard(Command::new("/bin/sh")
                .args(["-c", "printf 'ready\\n'; read -r line; exec /usr/bin/env -u TMUX_FIXTURE_ID /bin/sh -c 'printf \"removed\\n\"; read -r line'"])
                .env("TMUX_FIXTURE_ID", token)
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("start owned test child"));
        }

        fn proc_evidence_directory(
            pid: u32,
            uid: u32,
            token: &str,
            ticks: u64,
        ) -> tempfile::TempDir {
            let cache = env::current_dir().unwrap().join(".cache/ownership-tests");
            fs::create_dir_all(&cache).unwrap();
            let directory = tempfile::Builder::new()
                .prefix("proc-")
                .tempdir_in(cache)
                .unwrap();
            write_proc_evidence(directory.path(), pid, uid, token, ticks);

            return directory;
        }

        fn write_proc_evidence(directory: &Path, pid: u32, uid: u32, token: &str, ticks: u64) {
            fs::write(
                directory.join("status"),
                format!("Name:\tprivate-child\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
            )
            .unwrap();
            fs::write(
                directory.join("environ"),
                format!("TMUX_FIXTURE_ID={token}\0"),
            )
            .unwrap();
            fs::write(directory.join("stat"), format!("{pid} (private-child) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 {ticks} 20")).unwrap();
        }

        #[test]
        fn token_match_requires_one_exact_environment_entry() {
            assert!(exact_token(b"A=b\0TMUX_FIXTURE_ID=abc\0Z=x\0", "abc").unwrap());
            assert!(!exact_token(b"TMUX_FIXTURE_ID=abcd\0", "abc").unwrap());
            assert!(!exact_token(b"XTMUX_FIXTURE_ID=abc\0", "abc").unwrap());
            assert!(!exact_token(b"TMUX_FIXTURE_ID=wrong\0TMUX_FIXTURE_ID=abc\0", "abc").unwrap());
            assert!(exact_token(b"TMUX_FIXTURE_ID=abc", "abc").is_err());
        }

        #[test]
        fn parses_effective_uid_and_kernel_start_ticks() {
            assert_eq!(
                effective_uid(b"Name:\tx\nUid:\t7\t42\t9\t10\n").unwrap(),
                42
            );
            assert_eq!(start_ticks(b"123 (a ) strange\ncomm)) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654 20").unwrap(), 987_654);
            assert!(effective_uid(b"Uid: 1\n").is_err());
            assert!(start_ticks(b"123 (x) S 1").is_err());
        }

        #[test]
        fn refuses_caller_special_pids_and_wrong_token_without_signaling() {
            assert!(acquire(0, "irrelevant").unwrap().is_none());
            assert!(acquire(1, "irrelevant").unwrap().is_none());
            assert!(acquire(process::id(), "irrelevant").unwrap().is_none());
            let mut child = child("proof-wrong-token");
            let mut reader = BufReader::new(child.0.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");

            for rejected_token in ["different-token", "proof-wrong", "proof-wrong-token-extra"] {
                assert!(acquire(child.0.id(), rejected_token).unwrap().is_none());
                assert!(child.0.try_wait().unwrap().is_none());
            }
        }

        #[test]
        fn matching_marker_never_authorizes_a_foreign_effective_uid() {
            let uid = geteuid().as_raw();
            let directory =
                proc_evidence_directory(42, uid.wrapping_add(1), "private-uid-token", 100);
            let proc = File::open(directory.path()).unwrap();

            assert!(evidence(&proc, "private-uid-token").unwrap().is_none());

            write_proc_evidence(directory.path(), 42, uid, "private-uid-token", 100);
            assert_eq!(
                evidence(&proc, "private-uid-token").unwrap(),
                Some(Evidence {
                    uid,
                    start_ticks: 100
                })
            );
        }

        #[test]
        fn retained_proof_survives_exec_removing_marker_and_observes_exit() {
            let mut child = child("proof-retained-token");
            let mut reader = BufReader::new(child.0.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            let proof = acquire(child.0.id(), "proof-retained-token")
                .unwrap()
                .unwrap();
            assert!(proof.is_alive().unwrap());
            child
                .0
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"exec\n")
                .unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "removed\n");
            let directory = open_proc(child.0.id()).unwrap();
            assert!(
                !exact_token(
                    &read_at(&directory, "environ").unwrap(),
                    "proof-retained-token"
                )
                .unwrap()
            );
            assert_eq!(proof.pid(), child.0.id());
            assert!(
                acquire(child.0.id(), "proof-retained-token")
                    .unwrap()
                    .is_none()
            );
            proof.kill().unwrap();
            let status = child.0.wait().unwrap();
            assert_eq!(status.signal(), Some(9));
            assert!(!proof.is_alive().unwrap());
            proof.kill().unwrap();
        }

        #[test]
        fn changed_incarnation_uid_or_token_during_acquisition_never_produces_proof() {
            let mut child = child("proof-changing-evidence");
            let mut reader = BufReader::new(child.0.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            let pid = child.0.id();
            let native_pid = Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
            let uid = geteuid().as_raw();

            for (changed_uid, changed_ticks, changed_token) in [
                (uid, 101, "proof-changing-evidence"),
                (uid.wrapping_add(1), 100, "proof-changing-evidence"),
                (uid, 100, "different-token"),
            ] {
                let directory = proc_evidence_directory(pid, uid, "proof-changing-evidence", 100);
                let proc = File::open(directory.path()).unwrap();
                let before = evidence(&proc, "proof-changing-evidence").unwrap().unwrap();
                let pidfd = pidfd_open(native_pid, PidfdFlags::empty()).unwrap();

                // Change only the evidence between the two observations. The live
                // private child's pidfd is real; no signal is sent on rejection.
                write_proc_evidence(
                    directory.path(),
                    pid,
                    changed_uid,
                    changed_token,
                    changed_ticks,
                );

                assert!(
                    finish_acquisition(&proc, pid, pidfd, &before, "proof-changing-evidence")
                        .unwrap()
                        .is_none()
                );
                assert!(child.0.try_wait().unwrap().is_none());
            }
        }

        #[test]
        fn exec_removing_marker_during_acquisition_never_produces_proof() {
            let mut child = child("proof-removed-during-acquisition");
            let mut reader = BufReader::new(child.0.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            let pid = child.0.id();
            let directory = open_proc(pid).unwrap();
            let before = evidence(&directory, "proof-removed-during-acquisition")
                .unwrap()
                .unwrap();
            let native_pid = Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
            let pidfd = pidfd_open(native_pid, PidfdFlags::empty()).unwrap();

            child
                .0
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"exec\n")
                .unwrap();
            line.clear();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "removed\n");

            assert!(
                finish_acquisition(
                    &directory,
                    pid,
                    pidfd,
                    &before,
                    "proof-removed-during-acquisition"
                )
                .unwrap()
                .is_none()
            );
            assert!(child.0.try_wait().unwrap().is_none());
        }

        #[test]
        fn baseline_excludes_only_the_recorded_incarnation() {
            let mut child = child("baseline-incarnation");
            let mut reader = BufReader::new(child.0.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            let pid = child.0.id();
            let directory = open_proc(pid).unwrap();
            let observed = incarnation(&directory).unwrap();
            let mut baseline = Baseline {
                inaccessible: HashMap::new(),
            };
            baseline.inaccessible.insert(pid, (directory, observed));
            assert!(baseline.excludes(pid));
            baseline.inaccessible.get_mut(&pid).unwrap().1.start_ticks += 1;
            assert!(!baseline.excludes(pid));
            assert!(child.0.try_wait().unwrap().is_none());
        }

        #[test]
        fn sweep_finds_exact_token_and_reports_expired_deadline() {
            let mut child = child("proof-private-sweep");
            let mut reader = BufReader::new(child.0.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "ready\n");
            let baseline = Baseline::snapshot().unwrap();
            let result = sweep(
                &baseline,
                "proof-private-sweep",
                Instant::now() + Duration::from_secs(2),
            )
            .unwrap();
            assert_eq!(
                result
                    .processes
                    .iter()
                    .map(OwnedProcess::pid)
                    .collect::<Vec<_>>(),
                vec![child.0.id()]
            );
            let expired = sweep(&baseline, "proof-private-sweep", Instant::now()).unwrap();
            assert!(!expired.complete);
            assert!(expired.processes.is_empty());
            assert!(child.0.try_wait().unwrap().is_none());
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use std::io;
    use std::time::Instant;

    use super::Sweep;

    #[derive(Debug)]
    pub(in crate::testing) struct Baseline;

    impl Baseline {
        pub(in crate::testing) fn snapshot() -> io::Result<Self> {
            return Ok(Self);
        }
    }

    // No constructible proof exists without the Linux proc-directory/pidfd
    // protocol. The caller must use identity-guarded socket shutdown and retain
    // the fixture directory when process exit cannot be established.
    #[derive(Debug)]
    pub(in crate::testing) struct OwnedProcess {
        _unconstructible: std::convert::Infallible,
    }

    impl OwnedProcess {
        pub(in crate::testing) fn pid(&self) -> u32 {
            match self._unconstructible {}
        }

        pub(in crate::testing) fn is_alive(&self) -> io::Result<bool> {
            match self._unconstructible {}
        }

        pub(in crate::testing) fn kill(&self) -> io::Result<()> {
            match self._unconstructible {}
        }
    }

    pub(in crate::testing) fn acquire(_pid: u32, _token: &str) -> io::Result<Option<OwnedProcess>> {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "process ownership proof requires Linux proc and pidfds",
        ));
    }

    pub(in crate::testing) fn sweep(
        _baseline: &Baseline,
        _token: &str,
        _deadline: Instant,
    ) -> io::Result<Sweep> {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "process ownership sweep requires Linux proc and pidfds",
        ));
    }
}

pub(super) use platform::{Baseline, OwnedProcess, acquire, sweep};
