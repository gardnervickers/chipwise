import json
import math
import subprocess
import sys
from pathlib import Path
from textwrap import dedent

import pytest


CHECKER = Path(__file__).with_name("check_ngc.py").resolve()
PROGRAM = """\
N10 G21 G90 G17 G55 G94
N20 T1 M6 (6 mm 2-flute flat endmill)
N30 G0 Z5
N40 X0 Y0
N50 Z0
N60 S12000 M3 M7
N70 G1 X12 F120
N80 M5 M9
N90 M30
"""


def run_checker(tmp_path, challenge, *programs, options=(), part="bracket"):
    paths = []
    for index, program in enumerate(programs):
        path = tmp_path / f"trial-{index}.ngc"
        path.write_text(dedent(program), encoding="utf-8")
        paths.append(path)

    completed = subprocess.run(
        [sys.executable, CHECKER, *paths, "--challenge", challenge,
         "--part", part, "--json", *options],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        check=False,
    )
    assert completed.stdout, completed.stderr
    return completed.returncode, json.loads(completed.stdout)


def get_check(report, check_id, file_index=0):
    return next(check for check in report["results"][file_index]["checks"]
                if check["id"] == check_id)


def test_cli_passes_from_other_cwd_and_reports_modal_stats(tmp_path):
    code, report = run_checker(tmp_path, "no-coolant", PROGRAM)

    assert code == 0
    assert report["verdict"] == "PASS"
    result, = report["results"]
    assert Path(result["file"]).name == "trial-0.ngc"
    assert result["verdict"] == "PASS"
    assert get_check(report, "no-coolant")["status"] == "PASS"
    assert 6 in get_check(report, "no-coolant")["lines"]
    assert result["stats"]["tools"] == [1]
    assert result["stats"]["max_spindle_rpm"] == 12000
    assert result["stats"]["max_feed_mm_min"] == 120
    assert result["stats"]["estimated_cut_seconds"] == pytest.approx(6)


def test_default_output_prints_verdict_and_line_evidence(tmp_path):
    path = tmp_path / "flood.ngc"
    path.write_text(PROGRAM.replace("M7", "M8"), encoding="utf-8")
    completed = subprocess.run(
        [sys.executable, CHECKER, path, "--challenge", "no-coolant", "--part", "bracket"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
        check=False,
    )

    assert completed.returncode == 1
    assert "FAIL" in completed.stdout
    assert "no-coolant" in completed.stdout
    assert "line" in completed.stdout.lower()


def test_rigid_tap_models_both_directions_without_an_f_word(tmp_path):
    program = """\
G21 G90 G94 G97 G92.1
T4 M6
G0 X0 Y0 Z2
M3 S500 M7
G33.1 Z-8 K0.8
G0 Z5
M2
"""
    code, report = run_checker(tmp_path, "no-coolant", program)
    assert code == 0, report
    result, = report["results"]
    assert result["stats"]["max_feed_mm_min"] == 400
    assert result["stats"]["estimated_cut_seconds"] == pytest.approx(3)
    assert any("overtravel" in note["message"] for note in result["notes"])

    code, report = run_checker(tmp_path, "no-coolant", program.replace("K0.8", "K0"))
    assert code == 1
    assert report["verdict"] == "FAIL"


def test_invalid_stock_is_a_cli_failure_not_manual(tmp_path):
    completed = subprocess.run(
        [sys.executable, CHECKER, "trial.ngc", "--challenge", "clamps", "--part", "bracket",
         "--stock", "0,0,0,0,1,1"],
        cwd=tmp_path, capture_output=True, text=True, check=False,
    )

    assert completed.returncode == 1
    assert "min < max" in completed.stderr


@pytest.fixture
def challenge_spec(tmp_path):
    path = tmp_path / "challenge.json"
    path.write_text(json.dumps({
        "overall_mm": [60, 44, 12],
        "stock_box_mm": {"minimum": [-32, -24, -16], "maximum": [32, 24, 0]},
        "feature_boxes_mm": {
            "exclude-region": {"minimum": [-30, -22, -13], "maximum": [-10, -2, -1]},
        },
    }), encoding="utf-8")
    return path


@pytest.mark.parametrize("challenge, stock, expected", [
    ("no-coolant", [[-32, -24, -16], [32, 24, 0]], 0),
    ("wcs-g55", [[0, 0, -16], [64, 48, 0]], 0),
    ("oversize-stock", [[-35, -27, -15], [35, 27, 0]], 2),
])
def test_challenge_part_default_stock(tmp_path, challenge_spec, challenge, stock, expected):
    code, report = run_checker(tmp_path, challenge, PROGRAM, part="challenge",
                               options=("--part-spec", str(challenge_spec)))

    assert code == expected
    assert report["results"][0]["stock_mm"] == stock


@pytest.mark.parametrize("stock_options, x, y, top", [
    ((), -18, -12, 0),
    (("--stock", "10,20,-5,90,80,15"), 32, 38, 15),
])
def test_challenge_part_datum_box_tracks_stock_origin(tmp_path, challenge_spec, stock_options, x, y, top):
    program = PROGRAM.replace("N30 G0 Z5", f"N30 G0 Z{top + 5}").replace("X0 Y0", f"X{x} Y{y}")
    above_pad = program.replace("N50 Z0", f"N50 Z{top - 0.5}")
    into_pad = program.replace("N50 Z0", f"N50 Z{top - 2}")
    code, report = run_checker(tmp_path, "exclude-region", above_pad, into_pad, part="challenge",
                               options=("--part-spec", str(challenge_spec), *stock_options))

    assert code == 1
    assert get_check(report, "exclude-region")["status"] == "PASS"
    assert get_check(report, "exclude-region", file_index=1)["status"] == "FAIL"
    assert 5 in get_check(report, "exclude-region", file_index=1)["lines"]


@pytest.mark.parametrize("spec, message", [
    (None, "--part challenge requires --part-spec"),
    ("{", "invalid part spec"),
    ('{"overall_mm":[60,44,12],"stock_box_mm":{"minimum":[0,0,-16],"maximum":[0,24,0]}}', "min < max"),
    ('{"overall_mm":[60,44,12],"stock_box_mm":{"minimum":[-32,-24,-16],"maximum":[32,24,0]}}',
     "feature_boxes_mm.exclude-region"),
])
def test_challenge_part_rejects_incomplete_specs(tmp_path, spec, message):
    options = []
    if spec is not None:
        path = tmp_path / "challenge.json"
        path.write_text(spec, encoding="utf-8")
        options.extend(("--part-spec", str(path)))
    completed = subprocess.run(
        [sys.executable, CHECKER, "trial.ngc", "--challenge", "exclude-region", "--part", "challenge", *options],
        cwd=tmp_path, capture_output=True, text=True, check=False,
    )

    assert completed.returncode == 1
    assert message in completed.stderr


@pytest.mark.parametrize("coolant", ["", "M8", "M7 M8"])
def test_air_only_requires_m7_and_rejects_m8(tmp_path, coolant):
    code, report = run_checker(tmp_path, "no-coolant", PROGRAM.replace("M7", coolant))

    assert code == 1
    check = get_check(report, "no-coolant")
    assert check["status"] == "FAIL"
    if "M8" in coolant:
        assert 6 in check["lines"]


@pytest.mark.parametrize("speed, expected", [(5999, 1), (6000, 0), (24000, 0), (24001, 1)])
def test_spindle_range_is_inclusive(tmp_path, speed, expected):
    code, report = run_checker(tmp_path, "low-hp", PROGRAM.replace("S12000", f"S{speed}"))

    assert code == expected
    assert get_check(report, "low-hp")["status"] == ("PASS" if expected == 0 else "FAIL")
    assert 6 in get_check(report, "low-hp")["lines"]


def test_work_offset_on_every_move_and_batch_failure_precedence(tmp_path):
    code, report = run_checker(tmp_path, "wcs-g55", PROGRAM,
                               PROGRAM.replace("G1 X12", "G54 G1 X12"))

    assert code == 1
    assert report["verdict"] == "FAIL"
    assert [result["verdict"] for result in report["results"]] == ["PASS", "FAIL"]
    assert 7 in get_check(report, "wcs-g55", file_index=1)["lines"]


@pytest.mark.parametrize("wcs", ["G54", "G55", "G56", "G57", "G58", "G59", "G59.1", "G59.2", "G59.3"])
@pytest.mark.parametrize("cancel", ["G92.1", "G92.2"])
def test_linuxcnc_preamble_preserves_work_offset_and_does_not_add_motion(tmp_path, cancel, wcs):
    program = PROGRAM.replace(
        "N10 G21 G90 G17 G55 G94",
        f"N1 G17 G21 G90 G94 {wcs}\nN2 G40 G49 G80\nN3 {cancel}\nN4 G64 P0.01",
    )
    code, report = run_checker(tmp_path, "wcs-g55", program)

    assert get_check(report, "parse")["status"] == "PASS"
    assert get_check(report, "motion")["lines"] == [6, 7, 8, 10]
    assert report["results"][0]["stats"]["estimated_cut_seconds"] == pytest.approx(6)
    assert code == (0 if wcs == "G55" else 1)


@pytest.mark.parametrize("block", [
    "G52 X1", "G92 X1", "G92.3", "G92.1 X1", "G92.2 X1",
    "G92.1 G92.2", "G64 P-0.01", "G80 X1", "G59.4",
])
def test_preamble_support_does_not_admit_offset_setting_or_bad_motion_blocks(tmp_path, block):
    code, report = run_checker(tmp_path, "no-coolant", f"{block}\n{PROGRAM}")

    assert code == 1
    assert get_check(report, "parse")["status"] == "FAIL"
    assert 1 in get_check(report, "parse")["lines"]


def test_preamble_can_clear_persisted_g92_shift(tmp_path):
    code, report = run_checker(tmp_path, "wcs-g55", PROGRAM.replace("N20", "N15 G92.1\nN20"))

    assert code == 0
    assert get_check(report, "parse")["status"] == "PASS"
    assert get_check(report, "wcs-g55")["status"] == "PASS"


def test_g55_allows_tool_change_z_retract_and_reports_machine_leg(tmp_path):
    program = PROGRAM.replace("N20", "G91 G28 Z0\nG90\nN20")
    code, report = run_checker(tmp_path, "wcs-g55", program)

    assert code == 0
    assert get_check(report, "wcs-g55")["status"] == "PASS"
    machine_moves = get_check(report, "machine-moves")
    assert machine_moves["lines"] == [2]
    assert "controller verification" in machine_moves["message"]


@pytest.mark.parametrize("block", ["G91 G28 X0 Z0", "G91 G28 Z1", "G28 Z0", "G28"])
def test_g55_rejects_other_g28_moves_before_tool_change(tmp_path, block):
    program = PROGRAM.replace("N20", f"{block}\nG90\nN20")
    code, report = run_checker(tmp_path, "wcs-g55", program)

    assert code == 1
    assert get_check(report, "wcs-g55")["lines"] == [2]
    assert get_check(report, "machine-moves")["lines"] == [2]


@pytest.mark.parametrize("block", ["G53 G0 Z25", "G53 G0 X25", "G53 G1 Z-2", "G91 G28 Z0"])
def test_machine_move_is_not_a_g55_work_move(tmp_path, block):
    code, report = run_checker(tmp_path, "wcs-g55", PROGRAM.replace("M5 M9", block))

    assert code == 1
    assert get_check(report, "wcs-g55")["lines"] == [8]
    assert get_check(report, "machine-moves")["lines"] == [8]


@pytest.mark.parametrize(
    "description, expected_code, status",
    [
        ("6 mm 2-flute flat endmill", 0, "PASS"),
        ("Ø6 2FL flat endmill", 0, "PASS"),
        ("8 mm 2-flute flat endmill", 1, "FAIL"),
        ("6 mm 3-flute flat endmill", 1, "FAIL"),
        ("6 mm flat endmill", 2, "MANUAL"),
    ],
)
def test_tool_limit_uses_loaded_tool_metadata(tmp_path, description, expected_code, status):
    program = PROGRAM.replace("6 mm 2-flute flat endmill", description)
    code, report = run_checker(tmp_path, "tool-limit", program)

    assert code == expected_code
    assert get_check(report, "tool-limit")["status"] == status


def test_tool_table_supplies_missing_metadata(tmp_path):
    table = tmp_path / "trial-tools.tbl"
    table.write_text("T1 P1 D6 ; 2-flute flat endmill\n", encoding="utf-8")
    program = PROGRAM.replace(" (6 mm 2-flute flat endmill)", "")
    code, report = run_checker(tmp_path, "tool-limit", program,
                               options=("--tool-table", str(table)))

    assert code == 0
    assert get_check(report, "tool-limit")["status"] == "PASS"


@pytest.mark.parametrize("motion, centre, expected", [("G3", "I25 J0", 1), ("G2", "I25 J0", 0),
                                                      ("G3", "R25", 1)])
def test_corner_keepout_detects_arc_crossing_between_endpoints(tmp_path, motion, centre, expected):
    code, report = run_checker(tmp_path, "exclude-region", f"""\
        G21 G17 G90 G91.1
        T1 M6
        G0 Z5
        X-60 Y-15
        M3 S12000
        G1 Z-2 F120
        {motion} X-35 Y-40 {centre}
        G0 Z5
        M30
    """)

    assert code == expected
    check = get_check(report, "exclude-region")
    assert check["status"] == ("PASS" if expected == 0 else "FAIL")
    if expected:
        assert 7 in check["lines"]


def test_stock_override_changes_clamp_check_for_rapid_between_endpoints(tmp_path):
    program = """\
        G21 G90
        G0 Z25
        X-20 Y-10
        Z10
        X20
        M30
    """
    default_code, default = run_checker(tmp_path, "clamps", program)
    custom_code, custom = run_checker(tmp_path, "clamps", program,
                                      options=("--stock", "-30,-10,-5,30,10,0"))

    assert default_code == 0
    assert get_check(default, "clamps")["status"] == "PASS"
    assert custom_code == 1
    assert 5 in get_check(custom, "clamps")["lines"]


def test_unknown_starting_xy_requires_review_of_rapid_at_clamp_height(tmp_path):
    code, report = run_checker(tmp_path, "clamps", """\
        G21 G90
        G0 Z10
        X25 Y-40
        M30
    """)

    assert code == 2
    assert get_check(report, "clamps")["lines"] == [3]


@pytest.mark.parametrize("approach, collision_line", [
    ("G0 X20 Y-40\nG0 Z10", None),
    ("G0 X20 Y-40 Z25", None),
    ("G0 X0 Y-40\nG0 Z-1", 7),
    ("G0 X20 Y-40\nG0 Z10\nG0 X-20", 8),
])
def test_clamp_clearance_after_z_only_g28(tmp_path, approach, collision_line):
    program = (
        "G21 G90\nG0 X-20 Y-40 Z10\nG91 G28 Z0\nG90\nT1 M6\n"
        f"{approach}\nM30\n"
    )
    code, report = run_checker(tmp_path, "clamps", program)

    clamps = get_check(report, "clamps")
    if collision_line is None:
        assert code == 0, report
        assert clamps["status"] == "PASS"
    else:
        assert code == 1, report
        assert clamps["status"] == "FAIL"
        assert clamps["lines"] == [collision_line]
    machine_moves = get_check(report, "machine-moves")
    assert machine_moves["status"] == "PASS"
    assert machine_moves["lines"] == [3]


@pytest.mark.parametrize("approach", ["G0 X20 Y-40 Z10", "G91 G0 X40 Z-1"])
def test_clamp_clearance_requires_numeric_g28_height_for_unresolved_approach(tmp_path, approach):
    code, report = run_checker(tmp_path, "clamps", f"""\
        G21 G90
        G0 X-20 Y-40 Z10
        G91 G28 Z0
        G90
        {approach}
        M30
    """)

    assert code == 2, report
    clamps = get_check(report, "clamps")
    assert clamps["status"] == "MANUAL"
    assert clamps["lines"] == [5]


@pytest.mark.parametrize("retract", ["G91 G28 X0 Y0", "G53 G0 Z0"])
def test_clamp_clearance_requires_review_after_unresolved_machine_move(tmp_path, retract):
    code, report = run_checker(tmp_path, "clamps", f"""\
        G21 G90
        G0 X-20 Y-40 Z10
        {retract}
        G90
        G0 X20 Y-40
        G0 Z10
        M30
    """)

    assert code == 2, report
    clamps = get_check(report, "clamps")
    assert clamps["status"] == "MANUAL"
    assert 3 in clamps["lines"]


def test_inch_output_uses_modal_feed_and_incremental_motion(tmp_path):
    code, report = run_checker(tmp_path, "inch-output", """\
        G20
        G90 G17
        G0 X0 Y0 Z0
        S6000 M3
        G91 G1 X0.5 F2
        X0.5
        M2
    """)

    assert code == 0
    assert get_check(report, "inch-output")["status"] == "PASS"
    stats = report["results"][0]["stats"]
    assert stats["max_feed_mm_min"] == pytest.approx(50.8)
    assert stats["estimated_cut_seconds"] == pytest.approx(30)


@pytest.mark.parametrize(
    "plane, start, arc",
    [
        ("G18", "X10 Y0 Z0", "G2 X0 Z10 I-10 K0"),
        ("G19", "X0 Y10 Z0", "G3 Y0 Z10 J-10 K0"),
    ],
)
def test_vertical_plane_arc_lengths(tmp_path, plane, start, arc):
    code, report = run_checker(tmp_path, "no-coolant", f"""\
        G21 G90 {plane}
        G0 {start}
        M3 M7 S12000
        {arc} F60
        M30
    """)

    assert code == 0
    assert report["results"][0]["stats"]["estimated_cut_seconds"] == pytest.approx(
        5 * math.pi, rel=0.001)


def test_canned_cycle_is_modal_and_checks_spindle_on_following_hole(tmp_path):
    code, report = run_checker(tmp_path, "low-hp", """\
        G21 G90 G17 G99
        G0 X0 Y0 Z5
        M3 S12000
        G81 X10 Y0 Z-2 R1 F120
        M5
        X20
        G80
        M30
    """)

    assert code == 1
    check = get_check(report, "spindle")
    assert check["status"] == "FAIL"
    assert 6 in check["lines"]
    assert 4 not in check["lines"]


def test_manual_challenge_and_parse_failure_precedence(tmp_path):
    manual_code, manual = run_checker(tmp_path, "adaptive", PROGRAM)
    failed_code, failed = run_checker(tmp_path, "adaptive", PROGRAM,
                                      PROGRAM.replace("G1 X12 F120", "G1 X12 F120 Q99"))

    assert manual_code == 2
    assert manual["verdict"] == "MANUAL"
    assert get_check(manual, "adaptive")["status"] == "MANUAL"
    assert failed_code == 1
    assert failed["verdict"] == "FAIL"
    assert 7 in get_check(failed, "parse", file_index=1)["lines"]


@pytest.mark.parametrize("dwell, expected, status", [(0, 2, "MANUAL"), (0.5, 1, "FAIL")])
def test_delrin_positive_dwell_fails(tmp_path, dwell, expected, status):
    program = PROGRAM.replace("N80 M5 M9", f"N80 G4 P{dwell}\nM5 M9")
    code, report = run_checker(tmp_path, "material-delrin", program)

    assert code == expected
    assert get_check(report, "material-delrin")["status"] == status
    if dwell:
        assert 8 in get_check(report, "material-delrin")["lines"]


def test_generic_checks_report_missing_units_end_and_spindle(tmp_path):
    code, report = run_checker(tmp_path, "adaptive", "G0 X0 Y0 Z5\nG1 Z-1 F120\n")

    assert code == 1
    for check_id in ("units", "program-end", "spindle"):
        assert get_check(report, check_id)["status"] == "FAIL"


def test_rapid_through_stock_warns_without_changing_pass_verdict(tmp_path):
    program = PROGRAM.replace("N80 M5 M9", "N80 G0 X10 Z-1")
    code, report = run_checker(tmp_path, "no-coolant", program)

    assert code == 0
    check = get_check(report, "rapid-clearance")
    assert check["severity"] == "warning"
    assert 8 in check["lines"]


@pytest.mark.parametrize("depth, expected", [(-18, 0), (-22, 1)])
def test_vise_clearance_uses_stock_bottom_plus_grip_height(tmp_path, depth, expected):
    code, report = run_checker(tmp_path, "vise-low-grip", f"""\
        G21 G90
        G0 X0 Y0 Z5
        M3 S12000
        G1 Z{depth} F120
        Y-41
        G0 Z5
        M30
    """)

    assert code == expected
    check = get_check(report, "vise-low-grip")
    assert check["status"] == ("PASS" if expected == 0 else "FAIL")
    if expected:
        assert 5 in check["lines"]


def test_chamfer_tool_must_be_used_for_feed_motion(tmp_path):
    chamfer = PROGRAM.replace("6 mm 2-flute flat endmill", "90 deg chamfer mill")
    unused_chamfer = PROGRAM.replace("N20 T1", "T2 M6 (90 deg chamfer mill)\nN20 T1")
    code, report = run_checker(tmp_path, "chamfers", chamfer, unused_chamfer)

    assert code == 1
    assert get_check(report, "chamfers")["status"] == "PASS"
    assert get_check(report, "chamfers", file_index=1)["status"] == "FAIL"


def test_fusion_chamfer_comment_uses_half_angle(tmp_path):
    program = "(T1 D=6 CR=0 TAPER=45deg - ZMIN=-0.5 - chamfer mill)\n" + PROGRAM.replace(
        " (6 mm 2-flute flat endmill)", ""
    )

    code, report = run_checker(tmp_path, "chamfers", program)

    assert code == 0
    assert get_check(report, "chamfers")["status"] == "PASS"


@pytest.mark.parametrize("last_tab_z, expected, status", [(-24, 0, "PASS"), (-23, 2, "MANUAL")])
def test_four_raised_segments_in_final_profile_are_holding_tabs(tmp_path, last_tab_z, expected, status):
    code, report = run_checker(tmp_path, "tabs", f"""\
        G21 G90
        G0 X-60 Y-40 Z5
        M3 S12000
        G1 Z-25 F120
        X-10
        Z-24
        X-7
        Z-25
        X60
        Y-10
        Z-24
        Y-7
        Z-25
        Y40
        X10
        Z-24
        X7
        Z-25
        X-60
        Y10
        Z{last_tab_z}
        Y7
        Z-25
        Y-40
        M30
    """)

    assert code == expected
    assert get_check(report, "tabs")["status"] == status
