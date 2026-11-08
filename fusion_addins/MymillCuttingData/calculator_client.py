"""Run the palette's calculator commands in one Python process that stays running.

Starting Python and importing the calculator took longer than most calculations, and every calculation
paid for it. mymill_feeds.calculator_server keeps one process running that answers the same commands with
the same output. The process is replaced when the calculator code, runtime.json or the environment
changes. A calculation runs in a fresh process, as before, while the running process is busy with another
one, and when the process cannot start or stops. A calculation that runs out of time stops the process
and fails as it did before.
"""

import json
import os
import queue
import subprocess
import threading
import time

SERVER = "mymill_feeds.calculator_server"
COMMANDS = ("mymill_feeds.panel_cli", "mymill_feeds.workspace_cli")
# Folders under the repository whose files the calculator process may have loaded, and the file
# endings that count (empty: every file): the calculator package with its data and profiles, and the
# add-in modules it imports.
WATCHED = (("mymill_feeds", ""), ("fusion_addins", ".py"), ("crates/chipwise-feeds", ""))


def environment(config, base=None):
    env = dict(os.environ if base is None else base)
    env.pop("PYTHONHOME", None)
    env["PYTHONPATH"] = config["repo"]
    env["FUSION_CAM_CONFIG_ROOT"] = config.get("config_root", config["repo"])
    env["FUSION_CAM_FEEDS_BACKEND"] = "rust"
    env["FUSION_CAM_FEEDS_NATIVE"] = config.get("native", os.path.join(config["repo"], "target", "release", "chipwise-feeds-native"))
    env.pop("FUSION_CAM_FEEDS_NATIVE_SHA256", None)
    if config.get("native_sha256"):
        env["FUSION_CAM_FEEDS_NATIVE_SHA256"] = config["native_sha256"]
    return env


def run_once(config, command, text, timeout):
    """The command in a fresh Python process."""
    return subprocess.run([config["python"], "-m", command], input=text, capture_output=True, text=True,
                          timeout=timeout, cwd=config["repo"], env=environment(config))


def signature(config, env):
    """What the running process depends on: settings, environment and the calculator's files."""
    files = []
    for folder, ending in WATCHED:
        _scan(os.path.join(config["repo"], folder), ending, files)
    for path in (os.path.join(config["repo"], "Cargo.toml"), os.path.join(config["repo"], "Cargo.lock"), env["FUSION_CAM_FEEDS_NATIVE"]):
        try:
            stat = os.stat(path)
            files.append((path, stat.st_mtime_ns, stat.st_size))
        except OSError:
            files.append((path, None, None))
    return json.dumps(config, sort_keys=True), tuple(sorted(env.items())), tuple(sorted(files))


def _scan(folder, ending, files):
    try:
        entries = list(os.scandir(folder))
    except OSError:
        return
    for entry in entries:
        if entry.name.startswith(".") or entry.name == "__pycache__":
            continue
        try:
            if entry.is_dir():
                _scan(entry.path, ending, files)
            elif entry.name.endswith(ending):
                stat = entry.stat()
                files.append((entry.path, stat.st_mtime_ns, stat.st_size))
        except OSError:
            continue


class Calculator:
    """Runs calculator commands, in the running process when it can. Safe to call from any thread."""

    def __init__(self, log=print):
        self._log = log
        self._busy = threading.Lock()  # held while the running process works on a calculation
        self._guard = threading.Lock()  # guards _process and _stops
        self._process = None
        self._stops = 0  # counts stop() calls, so a process started while one runs is not kept
        self._failed = None  # the signature the process last failed to start with

    @property
    def pid(self):
        process = self._process
        return process.popen.pid if process is not None and process.popen.poll() is None else None

    def warm(self, config):
        """Start the process ahead of the first calculation."""
        if self._busy.acquire(blocking=False):
            try:
                self._current(config)
            finally:
                self._busy.release()

    def run(self, config, command, text, timeout):
        """What `python -m <command>` gives for this stdin, as subprocess.run returns it."""
        if command not in COMMANDS or not self._busy.acquire(blocking=False):
            return run_once(config, command, text, timeout)
        try:
            process = self._current(config)
            if process is None:
                return run_once(config, command, text, timeout)
            try:
                answer = process.ask(command, text, timeout)
            except _OutOfTime:
                self._discard(process)
                raise subprocess.TimeoutExpired([config["python"], "-m", command], timeout) from None
            if answer is None:
                if not process.ready:
                    self._failed = process.signature
                self._discard(process)
                self._log("Chipwise: the calculator process stopped; calculating in a fresh process.")
                return run_once(config, command, text, timeout)
            return subprocess.CompletedProcess([config["python"], "-m", command], answer["returncode"],
                                               answer["stdout"], answer["stderr"])
        finally:
            self._busy.release()

    def stop(self):
        """End the running process."""
        with self._guard:
            process, self._process = self._process, None
            self._stops += 1
        if process is not None:
            process.kill()

    def _current(self, config):
        """The running process for these settings and files, started if needed; None if it cannot start."""
        env = environment(config)
        wanted = signature(config, env)
        with self._guard:
            process, stops = self._process, self._stops
            if process is not None and process.signature == wanted and process.popen.poll() is None:
                return process
            self._process = None
        if process is not None:
            process.kill()
        if wanted == self._failed:
            return None
        try:
            process = _Process(config, env, wanted)
        except (OSError, ValueError) as error:
            self._failed = wanted
            self._log(f"Chipwise: could not start the calculator process ({error}); calculating in fresh processes.")
            return None
        with self._guard:
            if self._stops == stops:
                self._process = process
                return process
        process.kill()
        return None

    def _discard(self, process):
        with self._guard:
            if self._process is process:
                self._process = None
        process.kill()


class _OutOfTime(Exception):
    pass


class _Process:
    def __init__(self, config, env, signature):
        self.signature = signature
        self.ready = False
        self.popen = subprocess.Popen([config["python"], "-m", SERVER], stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=config["repo"],
                                      env=env, text=True, encoding="utf-8")
        self._lines = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        try:
            for line in self.popen.stdout:
                self._lines.put(line)
            self.popen.stdout.close()
        except (OSError, ValueError):
            pass
        self._lines.put(None)

    def ask(self, command, text, timeout):
        """The answer to one request; None when the process stopped. Raises _OutOfTime past the timeout."""
        deadline = time.monotonic() + timeout
        if not self.ready:
            message = self._next(deadline)
            if message is None or not message.get("ready"):
                return None
            self.ready = True
        try:
            self.popen.stdin.write(json.dumps({"command": command, "stdin": text}) + "\n")
            self.popen.stdin.flush()
        except (OSError, ValueError):
            return None
        answer = self._next(deadline)
        if answer is None or not {"stdout", "stderr", "returncode"} <= answer.keys():
            return None
        return answer

    def _next(self, deadline):
        try:
            line = self._lines.get(timeout=max(0.0, deadline - time.monotonic()))
        except queue.Empty:
            raise _OutOfTime from None
        if line is None:
            return None
        try:
            message = json.loads(line)
        except ValueError:
            return None
        return message if isinstance(message, dict) else None

    def kill(self):
        # Killing is safe whenever the process is idle or its calculation is no longer wanted: it keeps
        # nothing that needs saving. The reader thread closes stdout when it sees the end of it.
        try:
            self.popen.kill()
            self.popen.wait(timeout=5)
        except (OSError, subprocess.TimeoutExpired):
            pass
        try:
            self.popen.stdin.close()
        except (OSError, ValueError):
            pass
