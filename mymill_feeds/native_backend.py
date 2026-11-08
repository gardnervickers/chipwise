"""Explicit native feeds boundary used by Fusion's headless Python adapters.

Fusion requests Rust through FUSION_CAM_FEEDS_BACKEND=rust. Other Python callers
retain their existing implementation. A Rust failure never selects Python math.
The wire protocol carries explicit profile snapshots, never configuration paths.
"""
from __future__ import annotations

import atexit
import hashlib
import inspect
import json
import os
from pathlib import Path
import queue
import subprocess
import threading
import time
import types
from dataclasses import asdict, fields, is_dataclass
from functools import lru_cache, wraps
from typing import Any, get_args, get_origin, get_type_hints, Union

PROTOCOL = "chipwise-feeds-jsonl-v1"
ROOT = Path(__file__).resolve().parents[1]


class NativeBackendError(RuntimeError):
    """The selected native calculator is unavailable or incompatible."""


def source_digest(root=ROOT):
    """Match the build's path-delimited SHA-256, including embedded tables."""
    crate = Path(root) / "crates/chipwise-feeds"
    paths = [Path(root) / "Cargo.toml", Path(root) / "Cargo.lock", crate / "Cargo.toml", crate / "build.rs", *sorted((crate / "src").rglob("*"))]
    digest = hashlib.sha256()
    for path in sorted(path for path in paths if path.is_file()):
        digest.update(path.relative_to(root).as_posix().encode())
        digest.update(b"\0")
        digest.update(path.read_bytes())
        digest.update(b"\0")
    return digest.hexdigest()


class NativeCalculator:
    """One native process per Python worker; serialized, bounded JSONL requests.

    The timeout starts after acquiring the serialization lock. Fusion's outer
    calculator client separately bounds the complete operation, including queueing.
    """
    def __init__(self, binary, *, timeout=120, expected_digest=None, expected_binary_hash=None):
        self.binary = str(Path(binary).resolve())
        self.expected_binary_hash = expected_binary_hash
        self.timeout = timeout
        self.expected_digest = expected_digest if expected_digest is not None else source_digest()
        self._lock = threading.Lock()
        self._process = None
        self._lines = None
        self._serial = 0
        self._pid = os.getpid()

    def close(self):
        process, self._process = self._process, None
        if process is not None:
            try:
                process.kill()
                process.wait(timeout=5)
            except (OSError, subprocess.TimeoutExpired):
                pass
            try:
                process.stdin.close()
            except (OSError, ValueError):
                pass

    def _read(self, process, lines):
        try:
            for line in process.stdout:
                lines.put(line)
        finally:
            process.stdout.close()
            lines.put(None)

    def _message(self, deadline):
        try:
            line = self._lines.get(timeout=max(0, deadline - time.monotonic()))
        except queue.Empty:
            raise NativeBackendError("Rust feeds calculator timed out") from None
        if line is None:
            raise NativeBackendError("Rust feeds calculator exited without an answer")
        try:
            value = json.loads(line)
        except ValueError:
            raise NativeBackendError("Rust feeds calculator returned invalid JSON") from None
        if not isinstance(value, dict):
            raise NativeBackendError("Rust feeds calculator returned an invalid message")
        return value

    def _start(self, deadline):
        if self._process is not None and self._process.poll() is None:
            return
        self.close()
        if self.expected_binary_hash and hashlib.sha256(Path(self.binary).read_bytes()).hexdigest() != self.expected_binary_hash:
            raise NativeBackendError("Rust feeds binary hash differs from runtime.json; rebuild/configure the add-ins")
        self._process = subprocess.Popen([self.binary], stdin=subprocess.PIPE,
                                         stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                         text=True, encoding="utf-8")
        self._lines = queue.Queue()
        threading.Thread(target=self._read, args=(self._process, self._lines), daemon=True).start()
        hello = self._message(deadline)
        if hello.get("protocol") != PROTOCOL or not isinstance(hello.get("version"), str) or hello.get("source_sha256") != self.expected_digest:
            raise NativeBackendError("Rust feeds calculator is incompatible or stale; rebuild it for this checkout")

    def dispatch(self, kind, inputs):
        # Never share a process/pipe inherited through fork with the parent.
        if self._pid != os.getpid():
            self._pid, self._process = os.getpid(), None
            self._lock = threading.Lock()
        with self._lock:
            try:
                deadline = time.monotonic() + self.timeout
                self._start(deadline)
                self._serial += 1
                text = json.dumps({"id": self._serial, "kind": kind, "input": inputs}, allow_nan=False) + "\n"
                written = queue.Queue()
                process = self._process
                def write():
                    try:
                        process.stdin.write(text)
                        process.stdin.flush()
                        written.put(None)
                    except (OSError, ValueError) as error:
                        written.put(error)
                threading.Thread(target=write, daemon=True).start()
                try:
                    error = written.get(timeout=max(0, deadline - time.monotonic()))
                except queue.Empty:
                    raise NativeBackendError("Rust feeds calculator timed out while accepting a request") from None
                if error is not None:
                    raise error
                answer = self._message(deadline)
                if type(answer.get("id")) is not int or answer.get("id") != self._serial or type(answer.get("ok")) is not bool:
                    raise NativeBackendError("Rust feeds calculator returned an invalid request ID or result")
                if (answer["ok"] and "result" not in answer) or (not answer["ok"] and not isinstance(answer.get("error"), dict)):
                    raise NativeBackendError("Rust feeds calculator returned an invalid result envelope")
                return answer
            except (OSError, ValueError, NativeBackendError) as error:
                self.close()
                if isinstance(error, NativeBackendError):
                    raise
                raise NativeBackendError(f"Could not run Rust feeds calculator: {error}; rebuild/configure the native backend") from error


@lru_cache(maxsize=4)
def _calculator(binary, binary_hash):
    calculator = NativeCalculator(binary, expected_binary_hash=binary_hash)
    atexit.register(calculator.close)
    return calculator


def dispatch(kind, inputs):
    binary = os.environ.get("FUSION_CAM_FEEDS_NATIVE")
    if not binary:
        raise NativeBackendError("Rust feeds calculator is not configured; configure the Fusion add-ins with scripts/install_fusion_addins.py")
    return _calculator(binary, os.environ.get("FUSION_CAM_FEEDS_NATIVE_SHA256")).dispatch(kind, inputs)


def _decode(annotation, value):
    """Restore the existing public dataclasses, including nested tuple fields."""
    if value is None or annotation is Any:
        return value
    origin, args = get_origin(annotation), get_args(annotation)
    if origin in (Union, types.UnionType):
        return _decode(next(item for item in args if item is not type(None)), value)
    if origin in (tuple, list):
        result = [_decode(args[0], item) for item in value] if args else list(value)
        return tuple(result) if origin is tuple else result
    if origin is dict:
        return {key: _decode(args[1], item) for key, item in value.items()}
    if is_dataclass(annotation):
        hints = _hints(annotation)
        return annotation(**{field.name: _decode(hints[field.name], value[field.name])
                             for field in fields(annotation) if field.name in value})
    return value


@lru_cache(maxsize=None)
def _hints(annotation):
    return get_type_hints(annotation)


def _plain(value):
    if is_dataclass(value):
        return asdict(value)
    return value


def _profiles(values):
    from .profiles import load_tool_family_profile
    result = {name: _plain(values.pop(name)) for name in ("machine", "tool", "material", "strategy")}
    result["family"] = asdict(load_tool_family_profile(result["tool"]["family"]))
    result["provenance"] = {}
    return result


def _inputs(kind, values):
    values = {key: _plain(value) for key, value in values.items()}
    if kind in {"calculate", "resolve_defaults", "resolve_automatic_surface_speed", "calculate_thread_milling"}:
        return {"profiles": _profiles(values), "options": values}
    if kind in {"calculate_tapping", "calculate_reaming"}:
        return {"machine": values.pop("machine"), "material": values.pop("material"), "options": values}
    return values


def _raise(error):
    from .cutting_speed import DrillBelowSpindleMinimum, MissingDrillingSpeed
    from .drill_feeds import MissingDrillFeed
    from .engine import NoValidCutError
    from .models import CutResult
    category, message = error.get("type"), error.get("message", "Rust feeds calculation failed")
    if category == "NoValidCutError":
        # The Rust error already includes the compatibility diagnostic text.
        exception = NoValidCutError(message)
        exception.best_attempt = _decode(CutResult | None, error.get("best_attempt"))
        raise exception
    raise {"MissingDrillingSpeed": MissingDrillingSpeed,
           "DrillBelowSpindleMinimum": DrillBelowSpindleMinimum,
           "MissingDrillFeed": MissingDrillFeed}.get(category, ValueError)(message)


def native(function):
    """Keep the Python call contract, selecting Rust only when explicitly required."""
    signature = inspect.signature(function)
    @wraps(function)
    def call(*args, **kwargs):
        backend = os.environ.get("FUSION_CAM_FEEDS_BACKEND", "python")
        if backend == "python":
            return function(*args, **kwargs)
        if backend != "rust":
            raise NativeBackendError(f"Unknown feeds backend: {backend}")
        bound = signature.bind(*args, **kwargs)
        answer = dispatch(function.__name__, _inputs(function.__name__, dict(bound.arguments)))
        if not answer["ok"]:
            _raise(answer["error"])
        return _decode(_hints(function).get("return", Any), answer["result"])
    return call
