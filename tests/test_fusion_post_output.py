"""Run the real Autodesk engine; never execute the resulting programs on a mill."""

import os
from pathlib import Path
import re
import shutil
import subprocess

import pytest


ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "tests/fixtures/fusion_post"


@pytest.fixture(scope="module")
def engine():
    explicit = os.environ.get("AUTODESK_POST_ENGINE")
    if explicit:
        assert Path(explicit).is_file(), "AUTODESK_POST_ENGINE does not exist"
        return explicit
    candidates = sorted(Path.home().glob(
        "Library/Application Support/Autodesk/webdeploy/production/*/"
        "Autodesk Fusion.app/Contents/Libraries/Applications/CAM360/post"
    ))
    if candidates:
        return str(candidates[-1])
    if executable := shutil.which("post"):
        return executable
    if os.environ.get("REQUIRE_AUTODESK_POST_ENGINE") == "1":
        pytest.fail("Output coverage requires Autodesk's engine; set AUTODESK_POST_ENGINE")
    pytest.skip("Real Autodesk post engine unavailable; set AUTODESK_POST_ENGINE")


@pytest.fixture
def post(engine, tmp_path):
    def run(name, *, adapter="", properties=None):
        source = ROOT / "posts/linuxcnc/linuxcnc-probing.cps"
        if adapter:
            source = tmp_path / "adapted.cps"
            source.write_text((ROOT / "posts/linuxcnc/linuxcnc-probing.cps").read_text() + "\n" + adapter)
        output = tmp_path / "output.ngc"
        output.unlink(missing_ok=True)
        command = [engine, "--noeditor", "--noprogress", "--nointeraction", "--nobackup"]
        for key, value in (properties or {}).items():
            command += ["--property", key, str(value)]
        result = subprocess.run(
            command + [str(source), str(FIXTURES / name), str(output)],
            cwd=tmp_path, capture_output=True, text=True, timeout=30,
        )
        return result, output.read_text() if output.exists() else ""
    return run


def target_wcs(value):
    # Autodesk's benchmarks use output WCS 0. Override that callback value only,
    # retaining the real engine's tool, geometry, cycle and event processing.
    return """
var benchmarkParameter = onParameter;
onParameter = function(name, value) {
  if (name == "probe-output-work-offset") { value = %s; }
  benchmarkParameter(name, value);
};
""" % value


def blocks(text):
    return [re.sub(r"^N\d+\s+", "", line) for line in text.splitlines()]


def test_tool_changes_offsets_and_retract_order(post):
    result, text = post("toolchange.cnc")
    assert result.returncode == 0, result.stdout + result.stderr
    code = blocks(text)
    for number in (1, 2):
        change = code.index(f"T{number} M6")
        offset = next(i for i, line in enumerate(code) if re.search(rf"G43 .*H{number}\b", line))
        assert change < offset
        assert "G53 G0 Z0." in code[:change]
    second = code.index("T2 M6")
    assert code.index("M5") < second
    assert code[-3:] == ["G53 G0 Z0.", "M30", "%"]


@pytest.mark.parametrize("fixture,target,count", [
    ("probe_bore.cnc", "f360_probing-xy-circular-hole", 18),
    ("probe_rectangle.cnc", "f360_probing-xy-rectangular-boss", 19),
])
def test_probe_calls_match_subroutine_parameter_contract(post, fixture, target, count):
    result, text = post(fixture, adapter=target_wcs(1))
    assert result.returncode == 0, result.stdout + result.stderr
    line = next(line for line in text.splitlines() if f"o<{target}> call" in line)
    args = re.findall(r"\[([^]]+)\]", line)
    assert len(args) == count
    assert float(args[count - 8]) == 1  # output WCS precedes seven tolerance/report arguments
    macro = (FIXTURES / "macro-contracts" / (target + ".ngc")).read_text()
    assert f"#<printResults> = #{count}" in macro
    assert not re.search(r"\bM[34]\b", text)
    assert "M64" not in text and "M65" not in text


@pytest.mark.parametrize("value", [0, -1, 10])
def test_invalid_probe_wcs_is_rejected(post, value):
    result, _ = post("probe_bore.cnc", adapter=target_wcs(value))
    assert result.returncode != 0
    assert "Probe output work offset out of range" in result.stderr


def test_missing_probe_wcs_is_rejected(post):
    adapter = """
var benchmarkParameter = onParameter;
onParameter = function(name, value) {
  if (name != "probe-output-work-offset") { benchmarkParameter(name, value); }
};
"""
    result, _ = post("probe_bore.cnc", adapter=adapter)
    assert result.returncode != 0
    assert "Probe output work offset is missing" in result.stderr


def test_last_supported_probe_wcs_is_preserved(post):
    result, text = post("probe_bore.cnc", adapter=target_wcs(9))
    assert result.returncode == 0, result.stdout + result.stderr
    line = next(line for line in text.splitlines() if "o<f360_probing-xy-circular-hole> call" in line)
    assert float(re.findall(r"\[([^]]+)\]", line)[10]) == 9


def test_floating_tapping_option_emits_g84(post):
    result, text = post("tapping.cnc", properties={"useRigidTapping": "false"})
    assert result.returncode == 0, result.stdout + result.stderr
    assert "G84" in text and "G33.1" not in text


@pytest.mark.xfail(strict=True, reason="Review P1: part probing requires machine tool T99")
def test_probe_tool_other_than_t99_is_rejected(post):
    result, _ = post("probe_bore.cnc", adapter=target_wcs(1))
    assert result.returncode != 0  # benchmark uses probe T4


@pytest.mark.xfail(strict=True, reason="Review P1: metric Probe Basic settings used raw under G20")
def test_inch_probing_is_rejected_until_macro_units_are_supported(post):
    result, _ = post("probe_bore.cnc", adapter=target_wcs(1))
    assert result.returncode != 0  # benchmark emits G20


@pytest.mark.xfail(strict=True, reason="Review P1: manual tool flag emits M0 without updating tool identity")
def test_manual_tool_change_still_uses_linuxcnc_handshake(post):
    # Native Tool fields are read-only. Exercise the real writeToolCall callback
    # with its two consumed fields; do not pretend this is a native manual-tool fixture.
    adapter = """
var benchmarkToolCall = writeToolCall;
writeToolCall = function(t, insert) {
  benchmarkToolCall({number:t.number, manualToolChange:true}, insert);
};
"""
    result, text = post("toolchange.cnc", adapter=adapter)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "T1 M6" in text and "T2 M6" in text


@pytest.mark.xfail(strict=True, reason="Review P2: rigid tapping defaults on without spindle synchronization")
def test_default_tapping_does_not_require_unwired_spindle_encoder(post):
    result, text = post("tapping.cnc")
    assert result.returncode == 0, result.stdout + result.stderr
    assert "G33.1" not in text


@pytest.mark.xfail(strict=True, reason="Review P3: fractional WCS accepted and emitted")
def test_fractional_probe_wcs_is_rejected(post):
    result, _ = post("probe_bore.cnc", adapter=target_wcs(1.5))
    assert result.returncode != 0
