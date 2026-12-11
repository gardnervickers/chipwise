"""Python interface to the native feeds calculator.

The wire protocol carries explicit profile snapshots, never configuration paths.
"""
from __future__ import annotations

import atexit
import hashlib
import inspect
import json
import math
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
    root = Path(root)
    pin = root / "mymill_feeds" / "_native.sha256"
    if pin.is_file():
        return pin.read_text(encoding="ascii").strip()
    crate = root / "crates/chipwise-feeds"
    paths = [Path(root) / "Cargo.toml", Path(root) / "Cargo.lock", crate / "Cargo.toml", crate / "build.rs", *sorted((crate / "src").rglob("*"))]
    trig = root / "crates/chipwise-trig"
    paths.extend([trig / "Cargo.toml", *(trig / "src").rglob("*")])
    digest = hashlib.sha256()
    for path in sorted(path for path in paths if path.is_file()):
        digest.update(path.relative_to(root).as_posix().encode())
        digest.update(b"\0")
        digest.update(path.read_bytes())
        digest.update(b"\0")
    return digest.hexdigest()


class NativeCalculator:
    """One native process per Python worker; serialized, bounded JSONL requests.

    The timeout starts after acquiring the serialization lock.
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
            raise NativeBackendError("Rust feeds binary hash differs from FUSION_CAM_FEEDS_NATIVE_SHA256")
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
            # Reject non-JSON call arguments as input errors before starting the worker.
            self._serial += 1
            text = json.dumps({"id": self._serial, "kind": kind, "input": inputs}, allow_nan=False) + "\n"
            try:
                deadline = time.monotonic() + self.timeout
                self._start(deadline)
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
    backend = os.environ.get("FUSION_CAM_FEEDS_BACKEND")
    if backend not in (None, "rust"):
        raise NativeBackendError(f"Unknown feeds backend: {backend}")
    binary = os.environ.get("FUSION_CAM_FEEDS_NATIVE")
    if binary is None and backend is None:
        target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
        binary = str(target / "release" / "chipwise-feeds-native")
    if not binary:
        raise NativeBackendError("Rust feeds calculator is not configured; set FUSION_CAM_FEEDS_NATIVE to the chipwise-feeds-native executable")
    return _calculator(binary, os.environ.get("FUSION_CAM_FEEDS_NATIVE_SHA256")).dispatch(kind, inputs)


def _decode(annotation, value):
    """Restore the existing public dataclasses, including nested tuple fields."""
    if value is None or annotation is Any:
        return value
    origin, args = get_origin(annotation), get_args(annotation)
    if origin in (Union, types.UnionType):
        return _decode(next(item for item in args if item is not type(None)), value)
    if origin is tuple and args and args[-1] is not Ellipsis:
        return tuple(_decode(kind, item) for kind, item in zip(args, value, strict=True))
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
    if isinstance(value, dict):
        return {key: _plain(item) for key, item in value.items()}
    if isinstance(value, (tuple, list)):
        return [_plain(item) for item in value]
    return value


def _profiles(values):
    from .profiles import load_tool_family_profile
    result = {name: _plain(values.pop(name)) for name in ("machine", "tool", "material", "strategy")}
    result["family"] = asdict(load_tool_family_profile(result["tool"]["family"]))
    result["provenance"] = {}
    return result


def _inputs(kind, values):
    # Preserve field-specific input diagnostics for Python-only types and
    # non-finite numbers that cannot be sent through the JSON protocol.
    if kind == "adaptive_ramp_feed" and isinstance(values.get("context"), dict):
        # Non-finite optional geometry is unknown. The native resolver
        # preserves the source feed when it cannot establish the ramp.
        values["context"] = {
            key: None if isinstance(v, float) and not math.isfinite(v) else v
            for key, v in values["context"].items()
        }
    if kind == "resolve_operation_mode":
        if not isinstance(values["calculation_mode"], str):
            raise ValueError("calculation_mode must be a string")
        flag = values["radial_chip_thinning"]
        if flag is not None and not isinstance(flag, bool):
            raise ValueError("radial_chip_thinning must be a boolean or None")
    if kind == "estimate_shallow_ramp_feed":
        angle = values["ramp_angle_deg"]
        if (values["ramp_capable"] is not True or type(angle) not in (int, float)
                or not math.isfinite(angle)):
            raise ValueError("Ramp capability or angle unknown; preserve source ramp feed")
    if kind in {"planar_circular_feed", "resolve_automatic_surface_speed"}:
        for key, value in values.items():
            if isinstance(value, bool) or isinstance(value, float) and not math.isfinite(value):
                raise ValueError(f"{key} must be finite and positive")
    if kind == "drill_pilot_advice":
        from .engine import request_snapshot
        return {"request": request_snapshot(values["request"]), "best": _plain(values["best"])}
    values = _plain(values)
    if kind in {"calculate", "resolve_defaults", "resolve_surface_speed",
                "resolve_automatic_surface_speed", "calculate_thread_milling"}:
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
        raise NoValidCutError(message, _decode(CutResult | None, error.get("best_attempt")))
    raise {"MissingDrillingSpeed": MissingDrillingSpeed,
           "DrillBelowSpindleMinimum": DrillBelowSpindleMinimum,
           "MissingDrillFeed": MissingDrillFeed}.get(category, ValueError)(message)


def invoke(kind, inputs, result_type):
    """Send one explicit snapshot and restore the declared result type."""
    answer = dispatch(kind, inputs)
    if not answer["ok"]:
        _raise(answer["error"])
    result = _decode(result_type, answer["result"])
    if kind == "adaptive_ramp_feed" and "limiting_factors" in result:
        result["limiting_factors"] = tuple(result["limiting_factors"])
    return result


def native(function):
    """Bind a typed Python signature to its same-named Rust operation."""
    signature = inspect.signature(function)

    @wraps(function)
    def call(*args, **kwargs):
        bound = signature.bind(*args, **kwargs)
        bound.apply_defaults()
        kind = function.__name__
        return invoke(kind, _inputs(kind, bound.arguments), _hints(function).get("return", Any))

    return call
