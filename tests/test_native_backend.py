"""Exercise the compiled feeds transport and its Python compatibility boundary."""
from dataclasses import asdict
import hashlib
import json
import os
from pathlib import Path
import stat
import sys

import pytest

from mymill_feeds.native_backend import NativeBackendError, NativeCalculator, _decode, source_digest

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/release/chipwise-feeds-native"
# One deadline covers starting a fake server (a fresh interpreter) and its answer. A test that
# expects an answer returns when it comes, so only tests that expect a timeout use a short one.
ANSWER_TIMEOUT = 30


def _server(tmp_path, body, hello=None):
    script = tmp_path / "fake-native"
    hello = {"protocol": "chipwise-feeds-jsonl-v1", "version": "0.1.0", "source_sha256": "test"} if hello is None else hello
    script.write_text(f"#!{sys.executable}\nimport json,sys,time\nprint({json.dumps(hello)!r},flush=True)\n" + body)
    script.chmod(script.stat().st_mode | stat.S_IXUSR)
    return script


@pytest.mark.parametrize("hello", [{}, {"protocol": "old", "source_sha256": "test"},
                                   {"protocol": "chipwise-feeds-jsonl-v1", "source_sha256": "stale"}])
def test_reject_incompatible_or_stale_native(tmp_path, hello):
    client = NativeCalculator(_server(tmp_path, "time.sleep(2)\n", hello), expected_digest="test",
                              timeout=ANSWER_TIMEOUT)
    with pytest.raises(NativeBackendError, match="incompatible or stale"):
        client.dispatch("calculate", {})
    assert client._process is None


@pytest.mark.parametrize("body,match", [
    ('for line in sys.stdin:\n print("broken",flush=True)\n', "invalid JSON"),
    ('for line in sys.stdin:\n print(json.dumps({"id":999,"ok":True,"result":{}}),flush=True)\n', "request ID"),
    ('for line in sys.stdin:\n print(json.dumps({"id":True,"ok":True,"result":{}}),flush=True)\n', "request ID"),
    ('for line in sys.stdin:\n print(json.dumps({"id":1.0,"ok":True,"result":{}}),flush=True)\n', "request ID"),
    ('for line in sys.stdin:\n print(json.dumps({"id":json.loads(line)["id"],"ok":True}),flush=True)\n', "result envelope"),
    ('sys.stdin.readline()\nsys.exit(0)\n', "exited"),
    ('time.sleep(10)\n', "timed out"),
])
def test_protocol_failure_stops_native(tmp_path, body, match):
    timeout = .2 if match == "timed out" else ANSWER_TIMEOUT
    client = NativeCalculator(_server(tmp_path, body), expected_digest="test", timeout=timeout)
    with pytest.raises(NativeBackendError, match=match):
        client.dispatch("calculate", {})
    assert client._process is None


def test_deadline_also_bounds_blocked_stdin_write(tmp_path):
    # The server must start and greet inside the deadline before the write can block on it.
    client = NativeCalculator(_server(tmp_path, "time.sleep(60)\n"), expected_digest="test", timeout=5)
    with pytest.raises(NativeBackendError, match="timed out while accepting"):
        client.dispatch("calculate", {"large": "x" * (4 * 1024 * 1024)})
    assert client._process is None


def test_binary_hash_mismatch_rejected_before_execution(tmp_path):
    binary = _server(tmp_path, "sys.exit(0)\n")
    client = NativeCalculator(binary, expected_digest="test", expected_binary_hash="bad")
    with pytest.raises(NativeBackendError, match="binary hash differs"):
        client.dispatch("calculate", {})
    assert client._process is None


def test_missing_binary_fails_without_python_calculation(tmp_path):
    client = NativeCalculator(tmp_path / "missing-native", expected_digest="test")
    with pytest.raises(NativeBackendError, match="Could not run Rust"):
        client.dispatch("calculate", {})


def _equivalent(actual, expected, relative, absolute):
    if isinstance(expected, bool) or expected is None or isinstance(expected, str):
        assert actual == expected
    elif isinstance(expected, (int, float)):
        assert actual == pytest.approx(expected, rel=relative, abs=absolute)
    elif isinstance(expected, list):
        assert len(actual) == len(expected)
        for left, right in zip(actual, expected):
            _equivalent(left, right, relative, absolute)
    else:
        assert actual.keys() == expected.keys()
        for key in expected:
            _equivalent(actual[key], expected[key], relative, absolute)


def test_compiled_transport_matches_all_311_frozen_python_cases():
    assert BINARY.is_file(), "Build with nix develop -c cargo build --locked --release -p chipwise-feeds --bin chipwise-feeds-native"
    client = NativeCalculator(BINARY, expected_binary_hash=hashlib.sha256(BINARY.read_bytes()).hexdigest())
    count = 0
    try:
        for path in sorted((ROOT / "tests/fixtures/rust-feeds").glob("*.json")):
            document = json.loads(path.read_text())
            for case in document["cases"]:
                answer = client.dispatch(case["kind"], case["input"])
                answer.pop("id")
                try:
                    _equivalent(answer, case["expected"], document["tolerances"]["float_relative"],
                                document["tolerances"]["float_absolute"])
                except AssertionError as error:
                    raise AssertionError(f'{path.name}:{case["id"]}: {error}') from error
                count += 1
        assert count == 311
    finally:
        client.close()


def test_native_facade_restores_nested_dataclasses_and_python_api(monkeypatch):
    from mymill_feeds import native_calculations
    from mymill_feeds.models import CutResult, FeedDiagnostics, Range, ToolProfile
    from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(BINARY))
    outcome = native_calculations.calculate(load_machine_profile("pm728vt"),
        ToolProfile(name="fixture", tool_material="carbide", diameter_mm=6.35, flutes=3, stickout_mm=25, flute_length_mm=19),
        load_material_profile("aluminum"), load_strategy_profile("standard"),
        doc_mm=Range.fixed(1), woc_mm=Range.fixed(.5), restarts=4)
    assert isinstance(outcome.result, CutResult)
    assert isinstance(outcome.result.feed_diagnostics, FeedDiagnostics)
    assert isinstance(outcome.request.constraints.doc_mm, Range)
    assert isinstance(outcome.request.machine.speed_ranges, tuple)
    assert outcome.result.valid
    assert outcome.defaults["chipload"].summary
    json.dumps(asdict(outcome), allow_nan=False)


def test_configured_recipe_addin_runs_actual_native_calculations(tmp_path, monkeypatch):
    from mymill_feeds import native_calculations, recipe_cli
    from fusion_addins.MymillRecipeGenerator.recipe_runner import run_recipe_generator
    from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile
    from mymill_feeds.recipe_cli import _tool_from_record
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(BINARY))
    # Exercise recipe orchestration after making Python solver execution fail.
    def forbidden(*args, **kwargs):
        raise AssertionError("Python solver called in native recipe route")
    monkeypatch.setattr(native_calculations.calculate.__wrapped__, "__code__", forbidden.__code__)
    record = {"type":"flat end mill", "BMC":"carbide", "unit":"millimeters",
              "description":"native test", "geometry":{"DC":6.35,"NOF":3,"LCF":18,"LB":25}}
    tool, _ = _tool_from_record(record, index=0, default_tool_material="carbide")
    recipe = recipe_cli._recipe(tool, load_machine_profile("pm728vt"), load_material_profile("aluminum"),
                                load_strategy_profile("standard"), 0, 4)
    assert recipe["ok"] and recipe["fusion_preset"]["spindle_speed_rpm"] > 0
    # The public Fusion runner must carry the native binding into its real child.
    runtime = tmp_path / "fusion_addins/MymillRecipeGenerator"
    runtime.mkdir(parents=True)
    (runtime / "runtime.json").write_text(json.dumps({"python":sys.executable, "native":str(BINARY),
        "native_sha256":hashlib.sha256(BINARY.read_bytes()).hexdigest(),
        "config_root":os.environ["FUSION_CAM_CONFIG_ROOT"]}))
    import subprocess
    def runner(command, **kwargs):
        # The fixture root supplies runtime.json; actual code stays in this checkout.
        assert kwargs["env"]["FUSION_CAM_FEEDS_BACKEND"] == "rust"
        assert kwargs["env"]["FUSION_CAM_FEEDS_NATIVE"] == str(BINARY)
        kwargs["cwd"] = str(ROOT)
        kwargs["env"]["PYTHONPATH"] = str(ROOT)
        return subprocess.run([*command, "--workers", "1"], **kwargs)
    output = run_recipe_generator(json.dumps({"data":[record]}), repo_root=tmp_path,
        machine="pm728vt", materials=["aluminum"], strategies=["standard"], restarts=4, runner=runner)
    assert output.command[:3] == [sys.executable, "-m", "mymill_feeds.recipe_cli"]
    assert output.returncode == 0 and output.payload["ok"]
    assert output.payload["tools"][0]["recipes"][0]["ok"]


def test_native_planar_reference_conversion_never_calls_python_math(monkeypatch):
    from mymill_feeds import native_calculations
    from mymill_feeds.path_feed import CircularFeedResult
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(BINARY))
    def forbidden(*args, **kwargs):
        raise AssertionError("Python circular-feed math called in native route")
    monkeypatch.setattr(native_calculations.planar_circular_feed.__wrapped__, "__code__", forbidden.__code__)
    converted = native_calculations.planar_circular_feed(
        feed_mm_min=500, input_reference="contour", contour_diameter_mm=10,
        cutter_diameter_mm=6, side="internal", max_feed_mm_min=600)
    assert isinstance(converted, CircularFeedResult)
    assert converted.tool_center_feed_mm_min == pytest.approx(200)
    assert converted.contour_feed_mm_min == pytest.approx(500)
    assert converted.within_feed_limit
    assert converted.input_reference == "contour"
    json.dumps(converted.as_dict(), allow_nan=False)


def test_native_planar_missing_binary_refuses_without_reference_fallback(tmp_path, monkeypatch):
    from mymill_feeds import native_calculations
    monkeypatch.setenv("FUSION_CAM_FEEDS_BACKEND", "rust")
    monkeypatch.setenv("FUSION_CAM_FEEDS_NATIVE", str(tmp_path / "missing-native"))
    def forbidden(*args, **kwargs):
        raise AssertionError("Python circular-feed fallback called")
    monkeypatch.setattr(native_calculations.planar_circular_feed.__wrapped__, "__code__", forbidden.__code__)
    with pytest.raises(NativeBackendError, match="Could not run Rust"):
        native_calculations.planar_circular_feed(
            feed_mm_min=500, input_reference="contour", contour_diameter_mm=10,
            cutter_diameter_mm=6, side="internal", max_feed_mm_min=600)
