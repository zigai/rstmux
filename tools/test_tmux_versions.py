#!/usr/bin/env python3
"""Run explicitly scoped Cargo tests sequentially against exact tmux releases."""

import argparse
from dataclasses import dataclass
import os
from pathlib import Path
import re
import selectors
import signal
import subprocess
import sys
import time

TIMEOUT = 60
RELEASE = re.compile(r"[1-9][0-9]*\.(?:0|[1-9][0-9]*)[a-z]?")
SUMMARY = re.compile(
    rb"^test result: (?:ok|FAILED)\. ([0-9]+) passed; ([0-9]+) failed; ([0-9]+) ignored;"
)


@dataclass(frozen=True)
class Binary:
    release: str
    path: Path


class UsageError(ValueError):
    """An invalid runner invocation, before any child is started."""


def cargo_arguments(args: list[str]) -> list[str]:
    """Accept only named integration targets or a filtered library target."""
    if "--" in args:
        boundary = args.index("--")
        selection, harness = args[:boundary], args[boundary + 1:]
        if not harness or any(arg not in {"--exact", "--nocapture"} for arg in harness):
            raise UsageError("only --exact and --nocapture may follow the second --")
    else:
        selection, harness = args, []
    targets = 0
    library = False
    test_filter = None
    index = 0
    while index < len(selection):
        arg = selection[index]
        if arg == "--test":
            index += 1
            if library or index == len(selection) or not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_-]*", selection[index]):
                raise UsageError("--test requires a target name and cannot accompany --lib")
            targets += 1
        elif arg == "--lib":
            if library or targets:
                raise UsageError("--lib must be the only target selector")
            library = True
        elif not arg or arg.startswith("-") or "\0" in arg or test_filter is not None:
            raise UsageError(f"unsupported Cargo test argument: {arg!r}")
        else:
            test_filter = arg
        index += 1
    if not targets and not library:
        raise UsageError("select at least one --test NAME, or --lib with a test-name filter")
    if library and test_filter is None:
        raise UsageError("--lib requires a test-name filter")
    return selection + (["--", *harness] if harness else [])


def parse_arguments(argv: list[str]) -> tuple[list[Binary], list[str]]:
    parser = argparse.ArgumentParser(
        add_help=False, allow_abbrev=False,
        description=__doc__,
        epilog="Example: --binary 3.8=/cache/tmux -- --test read --test batch",
    )
    parser.add_argument("--help", action="help", help="Show this help message and exit")
    parser.add_argument("--binary", action="append", required=True, metavar="RELEASE=/absolute/path",
                        help="Select an exact release and executable (repeatable)")
    if "--" not in argv:
        if "--help" in argv:
            parser.parse_args(argv)
        raise UsageError("separate runner options from Cargo test arguments with --")
    boundary = argv.index("--")
    options = parser.parse_args(argv[:boundary])
    cargo = cargo_arguments(argv[boundary + 1:])
    binaries = []
    releases = set()
    for value in options.binary:
        release, separator, path_text = value.partition("=")
        if not separator or not RELEASE.fullmatch(release):
            raise UsageError(f"invalid release declaration: {value!r}")
        if release in releases:
            raise UsageError(f"duplicate release: {release}")
        path = Path(path_text)
        if "\0" in path_text or not path.is_absolute() or not path.is_file() or not os.access(path, os.X_OK):
            raise UsageError(f"binary must be an absolute executable file: {path_text!r}")
        releases.add(release)
        binaries.append(Binary(release, path))
    return binaries, cargo


def exit_status(code: int) -> int:
    return code if code >= 0 else 128 - code


def stop_child(child: subprocess.Popen) -> None:
    """Stop the owned test process group, including clients holding output pipes."""
    try:
        os.killpg(child.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    child.wait()


def run_tests(binary: Binary, args: list[str], timeout: float) -> int:
    env = os.environ.copy()
    env["TMUX_TEST_BINARY"] = str(binary.path)
    env["PATH"] = str(binary.path.parent) + os.pathsep + env.get("PATH", os.defpath)
    print(f"Testing tmux {binary.release}: {binary.path}", file=sys.stderr, flush=True)
    deadline = time.monotonic() + timeout
    passed = failed = 0
    pending = b""
    with subprocess.Popen(
        ["cargo", "test", "--features", "testing", *args], env=env,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True,
    ) as child:
        assert child.stdout is not None
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(child.stdout, selectors.EVENT_READ)
                while selector.get_map():
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        raise subprocess.TimeoutExpired(child.args, timeout)
                    for key, _ in selector.select(remaining):
                        chunk = os.read(key.fd, 65536)
                        if not chunk:
                            selector.unregister(key.fileobj)
                            continue
                        sys.stdout.buffer.write(chunk)
                        sys.stdout.buffer.flush()
                        lines = (pending + chunk).split(b"\n")
                        pending = lines.pop()
                        for line in lines:
                            match = SUMMARY.match(line)
                            if match:
                                passed += int(match[1])
                                failed += int(match[2])
                if pending:
                    match = SUMMARY.match(pending)
                    if match:
                        passed += int(match[1])
                        failed += int(match[2])
            code = child.wait(timeout=max(0, deadline - time.monotonic()))
        except subprocess.TimeoutExpired:
            stop_child(child)
            print(f"tmux {binary.release}: Cargo tests timed out after {timeout:g}s", file=sys.stderr)
            return 124
        except BaseException:
            stop_child(child)
            raise
    if code:
        print(f"tmux {binary.release}: Cargo tests exited with {exit_status(code)}", file=sys.stderr)
        return exit_status(code)
    if failed or passed == 0:
        print(f"tmux {binary.release}: no successful collection (passed={passed}, failed={failed})", file=sys.stderr)
        return 1
    return 0


def run(binaries: list[Binary], args: list[str], timeout: float = TIMEOUT) -> int:
    for binary in binaries:
        try:
            version = subprocess.run([str(binary.path), "-V"], capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            print(f"tmux {binary.release}: version check timed out", file=sys.stderr)
            return 124
        if version.returncode:
            sys.stdout.buffer.write(version.stdout)
            sys.stderr.buffer.write(version.stderr)
            return exit_status(version.returncode)
        if version.stdout not in {(f"tmux {binary.release}\n").encode(), (f"tmux {binary.release}").encode()}:
            print(f"tmux {binary.release}: unexpected -V output {version.stdout!r}", file=sys.stderr)
            return 1
        status = run_tests(binary, args, timeout)
        if status:
            return status
    return 0


def main(argv: list[str] | None = None) -> int:
    try:
        binaries, args = parse_arguments(sys.argv[1:] if argv is None else argv)
        return run(binaries, args)
    except UsageError as e:
        print(f"error: {e}\nUse --help for usage.", file=sys.stderr)
        return 2
    except OSError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    sys.exit(main())
