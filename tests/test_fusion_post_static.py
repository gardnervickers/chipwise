from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parents[1]
POST_PATH = REPO_ROOT / "linuxcnc-probing.cps"
FUSION_PROBING_DIR = REPO_ROOT / "subroutines" / "fusion_probing"
PROGRAM_COOLANT_PATH = REPO_ROOT / "subroutines" / "program_coolant.ngc"


def test_fusion_probe_subroutines_do_not_use_cpp_comments():
    offenders = []
    for path in sorted(FUSION_PROBING_DIR.glob("*.ngc")):
        for line_number, line in enumerate(path.read_text().splitlines(), start=1):
            if line.lstrip().startswith("//"):
                offenders.append(f"{path.relative_to(REPO_ROOT)}:{line_number}")

    assert offenders == []


def test_post_does_not_expose_probe_in_use_motion_dout():
    post = POST_PATH.read_text()

    assert "probeInUseChannel" not in post
    assert "TurnOutputOn" not in post
    assert "TurnOutputOff" not in post
    assert '"M64"' not in post
    assert '"M65"' not in post


def test_probe_output_wcs_must_be_explicit_for_non_inspection_probing():
    post = POST_PATH.read_text()

    assert "var probeOutputWorkOffset = undefined;" in post
    assert "Probe output work offset is missing" in post
    assert "probeOutputWorkOffset = (value > 0) ? value : 1" not in post


def test_low_level_probe_moves_require_probe_ready_guard():
    helper = (FUSION_PROBING_DIR / "f360_probe_ready.ngc").read_text()
    assert "#3014" in helper
    assert "#5400 NE #<probe_tool_number>" in helper
    assert "#5410 LE 0" in helper
    assert "#<_hal[motion.probe-input]>" in helper

    for name in ("f360_probe_x.ngc", "f360_probe_y.ngc", "f360_probe_z.ngc", "f360_probe_xy.ngc"):
        text = (FUSION_PROBING_DIR / name).read_text()
        assert "o<f360_probe_ready> call" in text
        assert text.index("o<f360_probe_ready> call") < text.index("G38.2")


def test_programmable_coolant_uses_applied_tool_offset_parameter():
    text = PROGRAM_COOLANT_PATH.read_text()

    assert "#<pc_tool_length> = #5083" in text
    assert "#<pc_tool_length> = #5403" not in text
