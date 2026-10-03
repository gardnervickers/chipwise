from pathlib import Path

POST_PATH = Path(__file__).resolve().parents[1] / "posts/linuxcnc/linuxcnc-probing.cps"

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
