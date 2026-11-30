#!/usr/bin/env python3
"""Refresh a clean Chipwise checkout and capture the running workbench."""

import argparse
from datetime import datetime, timezone
import fcntl
import json
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
from time import monotonic, sleep
from urllib.error import URLError
from urllib.request import ProxyHandler, build_opener


DEFAULT_PORT = 8792


def command(checkout, *args, capture=False):
    return subprocess.run(args, cwd=checkout, check=True, text=True,
                          stdout=subprocess.PIPE if capture else None).stdout


def update_checkout(checkout, ref):
    top = command(checkout, "git", "rev-parse", "--show-toplevel", capture=True).strip()
    if Path(top).resolve() != checkout:
        raise RuntimeError(f"{checkout} is not a checkout root")
    dirty = command(checkout, "git", "--no-optional-locks", "status", "--porcelain",
                    "--untracked-files=all", capture=True).strip()
    if dirty:
        raise RuntimeError(f"Checkout has local changes at {checkout}\n{dirty}")
    print(f"Fetching origin in {checkout}", flush=True)
    command(checkout, "robo-git", "fetch", "origin")
    commit = command(checkout, "git", "rev-parse", "--verify", "--end-of-options",
                     f"{ref}^{{commit}}", capture=True).strip()
    current = command(checkout, "git", "rev-parse", "HEAD", capture=True).strip()
    if current != commit:
        ancestry = subprocess.run(["git", "merge-base", "--is-ancestor", current, commit],
                                  cwd=checkout, check=False)
        if ancestry.returncode == 1:
            raise RuntimeError(f"Current commit {current} is outside {ref}'s history at {commit}. "
                               "Keep this checkout or move it explicitly before refreshing.")
        ancestry.check_returncode()
        command(checkout, "git", "switch", "--detach", commit)
    return commit


def build_server(checkout):
    command(checkout, sys.executable, "cam/scripts/fetch_camlib.py")
    env = os.environ.copy()
    env.setdefault("CARGO_BUILD_JOBS", str(max(1, (os.cpu_count() or 1) // 2)))
    print(f"Building chipwise-cam with {env['CARGO_BUILD_JOBS']} Cargo jobs", flush=True)
    args = ["cargo", "build", "--locked", "--release", "-p", "chipwise-cam-server",
            "--bin", "chipwise-cam", "--message-format=json"]
    binary = None
    with subprocess.Popen(args, cwd=checkout, env=env, text=True, stdout=subprocess.PIPE) as build:
        for line in build.stdout:
            if not line.startswith("{"):
                print(line, end="", flush=True)
                continue
            event = json.loads(line)
            reason = event.get("reason")
            if reason == "compiler-message":
                diagnostic = event["message"]
                print((diagnostic.get("rendered") or diagnostic["message"]).rstrip("\n"),
                      file=sys.stderr, flush=True)
            if (reason == "compiler-artifact" and event.get("executable")
                    and event["target"]["name"] == "chipwise-cam"):
                binary = Path(event["executable"])
        if build.wait():
            raise subprocess.CalledProcessError(build.returncode, args)
    if binary is None or not binary.is_file():
        raise RuntimeError("Cargo did not report the chipwise-cam executable")
    return binary


def ensure_playwright(web):
    pinned = json.loads((web / "package-lock.json").read_text())["packages"]
    for name in ("node_modules/playwright", "node_modules/playwright-core"):
        installed = web / name / "package.json"
        if (not installed.is_file()
                or json.loads(installed.read_text()).get("version") != pinned[name]["version"]):
            command(web, "npm", "ci", "--include=dev", "--no-audit", "--no-fund")
            break


def listeners(port):
    result = subprocess.run(["lsof", "-nP", "-t", f"-iTCP:{port}", "-sTCP:LISTEN"],
                            capture_output=True, text=True, check=False)
    if result.returncode == 1 and not result.stdout and not result.stderr:
        return set()
    if result.returncode:
        raise RuntimeError(f"lsof could not inspect port {port}: {result.stderr.strip()}")
    return {int(pid) for pid in result.stdout.split()}


def stop_old_server(port, pid_path):
    current = listeners(port)
    if not current:
        return
    if len(current) != 1:
        raise RuntimeError(f"Multiple listeners on port {port}: {sorted(current)}")
    recorded = pid_path.read_text().strip() if pid_path.is_file() else ""
    # Use the recorded PID only if it still owns the socket. A stale PID may be unrelated.
    pid = int(recorded) if recorded.isdecimal() and int(recorded) in current else next(iter(current))
    check = subprocess.run(["ps", "-p", str(pid), "-o", "comm="], capture_output=True,
                           text=True, check=False)
    executable = check.stdout.strip()
    if check.returncode or Path(executable).name != "chipwise-cam":
        raise RuntimeError(f"Port {port} is held by PID {pid} ({executable or 'unknown executable'})")
    if pid in listeners(port):
        print(f"Stopping chipwise-cam on port {port} (PID {pid})", flush=True)
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    deadline = monotonic() + 15
    while listeners(port):
        if monotonic() >= deadline:
            raise RuntimeError(f"Port {port} did not clear after stopping PID {pid}")
        sleep(0.2)


def wait_for_server(process, url, port, log):
    opener = build_opener(ProxyHandler({}))
    deadline = monotonic() + 30
    while monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"New server exited with status {process.returncode}. See {log}")
        try:
            with opener.open(url, timeout=1) as response:
                if response.status == 200 and process.pid in listeners(port):
                    return
        except (URLError, TimeoutError):
            pass
        sleep(0.2)
    raise RuntimeError(f"New server did not answer at {url}. See {log}")


def workspace_path(port, state, override):
    if override is None:
        override = Path.home() / "chipwise-jobs" if port == DEFAULT_PORT else state / "jobs"
    return override.expanduser().resolve()


def refresh(args, checkout, state):
    commit = update_checkout(checkout, args.ref)
    binary = build_server(checkout)
    web = checkout / "cam/web-next"
    ensure_playwright(web)

    output = args.screenshot_dir or Path("/tmp") / datetime.now(timezone.utc).strftime(
        "chipwise-tryout-%Y%m%dT%H%M%S.%fZ")
    output = output.expanduser().resolve()
    output.mkdir(parents=True, exist_ok=True)
    workspace = workspace_path(args.port, state, args.workspace)
    workspace.mkdir(parents=True, exist_ok=True)
    pid_path = state / "server.pid"
    log = output / "server.log"
    url = f"http://{args.host}:{args.port}/"
    helper = Path(__file__).resolve().with_suffix(".mjs")
    command(checkout, "node", str(helper), str(web), url, str(output), "--check")
    with log.open("a") as stream:
        stop_old_server(args.port, pid_path)
        process = subprocess.Popen(
            [binary, "serve", "--port", str(args.port), "--host", args.host,
             "--workspace", workspace], cwd=checkout, stdin=subprocess.DEVNULL,
            stdout=stream, stderr=subprocess.STDOUT, start_new_session=True,
        )
    try:
        wait_for_server(process, url, args.port, log)
        pending = pid_path.with_suffix(".tmp")
        pending.write_text(f"{process.pid}\n")
        pending.replace(pid_path)
    except (OSError, RuntimeError, KeyboardInterrupt):
        if process.poll() is None:
            process.terminate()
        raise
    print(f"URL {url}\nCommit {commit}\nLog {log}\nPID {process.pid}", flush=True)
    command(checkout, "node", str(helper), str(web), url, str(output))


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.ArgumentDefaultsHelpFormatter)
    parser.add_argument("--checkout", type=Path, default=Path("~/.claude/worktrees/chipwise-try"),
                        help="Git worktree to refresh")
    parser.add_argument("--port", type=int, default=DEFAULT_PORT, help="server port")
    parser.add_argument("--host", choices=("127.0.0.1", "localhost"), default="127.0.0.1",
                        help="bind address")
    parser.add_argument("--ref", default="origin/main", help="commit to serve after fetching origin")
    parser.add_argument("--screenshot-dir", type=Path,
                        help="screenshot and log directory (otherwise timestamped under /tmp)")
    parser.add_argument("--workspace", type=Path,
                        help=f"saved CAM job directory (defaults to ~/chipwise-jobs on port {DEFAULT_PORT} "
                             "and checkout-local per port elsewhere)")
    args = parser.parse_args()
    if not 1 <= args.port <= 65535:
        parser.error("--port must be between 1 and 65535")
    checkout = args.checkout.expanduser().resolve()
    state = checkout / ".cache/chipwise-tryout" / str(args.port)
    try:
        # Serialize refreshes of this checkout, including builds for different ports.
        if not checkout.is_dir():
            raise RuntimeError(f"Checkout does not exist: {checkout}")
        state.mkdir(parents=True, exist_ok=True)
        with (state.parent / "refresh.lock").open("a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError as error:
                raise RuntimeError(f"A refresh of {checkout} is running") from error
            refresh(args, checkout, state)
    except subprocess.CalledProcessError as error:
        print(f"tryout-refresh: {shlex.join(error.cmd)} exited with status {error.returncode}", file=sys.stderr)
        return 1
    except (OSError, RuntimeError, ValueError) as error:
        print(f"tryout-refresh: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
