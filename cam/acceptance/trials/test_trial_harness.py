from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import subprocess
import sys
from threading import Thread

import pytest

import pytest

import new_round
import score_trial


HERE = Path(__file__).resolve().parent


def cli(script, *args):
    return subprocess.run([sys.executable, HERE / script, *args], capture_output=True, text=True)


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


@pytest.fixture
def feature_set_file(tmp_path):
    path = tmp_path / "captured.json"
    new_round.write_json(path, {
        "version": 1,
        "server_url": "http://127.0.0.1:8793/",
        "server_commit": "served-commit",
        "fetched_utc": "2026-12-01T22:00:00+00:00",
        "operations": [{"id": "facing", "label": "Face stock"}],
        "materials": [{"id": "acetal", "label": "Acetal / Delrin"}],
        "machines": [{"id": "generic-mill", "label": "Generic LinuxCNC mill"}],
        "axis_modes": [{"id": "3-axis", "label": "3-axis"}],
        "posts": [{"id": "linuxcnc", "label": "LinuxCNC"}],
    })
    return path


@pytest.fixture
def workbench():
    responses = {
        "/api/next/kinds": ["roughing", "drilling", "facing", "slot"],
        "/api/operation-kinds": [
            {"id": "adaptive", "nativeKind": "roughing", "name": "Adaptive Wavefront"},
            {"id": "slot", "name": "Slot"},
            {"id": "facing", "name": "Face stock"},
            {"id": "unbuilt", "name": "Unbuilt operation"},
        ],
        "/api/materials": [{"id": "acetal", "name": "Acetal / Delrin"}],
        "/api/machines": [
            {"id": "mill", "name": "Mill"},
            {"id": "table", "name": "Rotary table", "rotaryAxes": ["A"]},
            {"id": "trunnion", "name": "Trunnion", "rotaryAxes": ["A", "C"]},
        ],
        "/api/posts": [{"id": "linuxcnc", "name": "LinuxCNC"}],
    }
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            if self.path not in responses:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps(responses[self.path]).encode())

        def log_message(self, *_):
            pass

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/", responses, requests
        finally:
            server.shutdown()
            thread.join()


def test_round_captures_served_registry_and_catalogs(tmp_path, workbench):
    url, responses, requests = workbench
    before = datetime.now(timezone.utc).replace(microsecond=0)
    run = cli("new_round.py", "live", "--part", "bracket", "--output-root", tmp_path,
              "--server-url", url, "--server-commit", "fake-server-commit")
    assert run.returncode == 0, run.stderr
    assert requests == list(responses)
    round_dir = Path(run.stdout.strip())
    snapshot = load(round_dir / "feature-set.json")
    assert snapshot["server_commit"] == "fake-server-commit"
    assert snapshot["server_url"] == url
    assert before <= datetime.fromisoformat(snapshot["fetched_utc"]) <= datetime.now(timezone.utc)
    # User-facing kinds from the picker, once each; registry IDs with no
    # picker row (here drilling) are aliases and never appear by raw ID.
    assert snapshot["operations"] == [
        {"id": "adaptive", "label": "Adaptive Wavefront"},
        {"id": "facing", "label": "Face stock"},
        {"id": "slot", "label": "Slot"},
    ]
    assert snapshot["materials"] == [{"id": "acetal", "label": "Acetal / Delrin"}]
    assert snapshot["posts"] == [{"id": "linuxcnc", "label": "LinuxCNC"}]
    assert {row["id"] for row in snapshot["axis_modes"]} == {"3-axis", "3+1-indexed", "3+2-indexed"}
    assert {row["id"] for row in snapshot["machines"]} == {"mill", "table", "trunnion"}
    feature_md = (round_dir / "feature-set.md").read_text(encoding="utf-8")
    assert "fake-server-commit" in feature_md
    assert "`slot` (Slot)" in feature_md
    assert "Unbuilt operation" not in feature_md

    responses["/api/machines"][-1]["axisModes"] = ["5-axis-continuous"]
    continuous = new_round.capture_feature_set(url, "fake-server-commit")
    assert {"id": "5-axis-continuous", "label": "5-axis continuous"} in continuous["axis_modes"]


def test_round_requires_a_server_or_a_feature_set(tmp_path, workbench):
    url, responses, _ = workbench
    del responses["/api/next/kinds"]
    run = cli("new_round.py", "no-capture", "--part", "bracket", "--output-root", tmp_path,
              "--server-url", url, "--server-commit", "served-commit")
    assert run.returncode == 1
    assert "/api/next/kinds" in run.stderr
    assert "--feature-set FILE" in run.stderr
    assert not (tmp_path / "rounds/no-capture").exists()


def test_live_capture_requires_server_commit(tmp_path):
    run = cli("new_round.py", "no-commit", "--part", "bracket", "--output-root", tmp_path)
    assert run.returncode == 1
    assert "Supply --server-commit for live capture or --feature-set FILE" in run.stderr


def test_seeded_bracket_only_round_preserves_step_and_does_not_overwrite(tmp_path, feature_set_file):
    arguments = ["--part", "bracket", "--seed", "42", "--output-root", tmp_path,
                 "--feature-set", feature_set_file]
    assignments = []
    for name in ("dry-a", "dry-b"):
        run = cli("new_round.py", name, *arguments)
        assert run.returncode == 0, run.stderr
        round_dir = Path(run.stdout.strip())
        manifest = load(round_dir / "manifest.json")
        assert manifest["server_commit"] == "served-commit"
        assert manifest["seed"] == 42
        assert manifest["mode"] == "smoke"
        assert load(round_dir / "feature-set.json") == load(feature_set_file)
        assert Path(manifest["server_event_dir"]) == tmp_path / "server" / name / "jobs"
        trial, = manifest["trials"]
        assignments.append(trial)
        part = round_dir / trial["part_file"]
        assert part.read_bytes() == (new_round.SAMPLES / "bracket.step").read_bytes()
        brief = (round_dir / trial["id"] / "brief.md").read_text(encoding="utf-8")
        assert str(part) in brief
        assert "`facing` (Face stock)" in brief
        assert "`acetal` (Acetal / Delrin)" in brief
        assert "Judge the posted job for unsafe or contradictory output" in brief
        assert "VERDICT: PASS|FAIL|BLOCKED\nMISSING FEATURES: <ids or none>\nFALSE READY: yes|no\n" in brief
        assert "${" not in brief
        assert (round_dir / trial["id"] / "screens").is_dir()
        assert not (round_dir / trial["id"] / "log.md").exists()
    assert assignments[0] == assignments[1]
    duplicate = cli("new_round.py", "dry-a", *arguments)
    assert duplicate.returncode == 1
    assert "already exists" in duplicate.stderr


def test_challenges_match_part_geometry():
    catalog = new_round.read_json(HERE.parent / "challenges.json")
    bracket = {c["id"] for c in new_round.eligible_challenges(catalog, "bracket")}
    assert "tabs" in bracket
    assert "chamfers" not in bracket
    for part in ("manifold", "mold"):
        assert {"tabs", "exclude-region"}.isdisjoint(
            c["id"] for c in new_round.eligible_challenges(catalog, part)
        )
    for kind in ("plate", "block"):
        spec = {"blank_kind": kind, "features": [{"kind": "fillet"}]}
        eligible = new_round.eligible_challenges(catalog, "challenge", spec)
        assert any(c["id"] == "tabs" for c in eligible) == (kind == "plate")
        assert all(c["id"] != "chamfers" for c in eligible)


def test_goal_mode_filters_unavailable_challenges_and_names_feature_gaps(tmp_path, feature_set_file):
    arguments = ["--part", "bracket", "--seed", "42", "--feature-set", feature_set_file,
                 "--output-root", tmp_path]
    catalog = {row["id"]: set(row["required_features"])
               for row in new_round.read_json(HERE.parent / "challenges.json")}
    features = load(feature_set_file)
    supported = new_round.feature_ids(features)

    smoke = cli("new_round.py", "smoke", "--mode", "smoke", *arguments)
    goal = cli("new_round.py", "goal", "--mode", "goal", *arguments)
    assert smoke.returncode == goal.returncode == 0, (smoke.stderr, goal.stderr)
    smoke_trial, = load(Path(smoke.stdout.strip()) / "manifest.json")["trials"]
    goal_manifest = load(Path(goal.stdout.strip()) / "manifest.json")
    goal_trial, = goal_manifest["trials"]
    assert goal_manifest["mode"] == "goal"
    assert catalog[smoke_trial["challenge"]] - supported
    assert catalog[goal_trial["challenge"]] <= supported

    features["axis_modes"] = []
    new_round.write_json(feature_set_file, features)
    blocked = cli("new_round.py", "gap", "--mode", "goal", *arguments)
    assert blocked.returncode == 1
    assert "No eligible goal challenge for bracket" in blocked.stderr
    assert "finish-pattern needs 3-axis, flat_finish" in blocked.stderr
    assert not (tmp_path / "rounds/gap").exists()


def make_reports(round_dir, reports):
    trials = []
    for index, (verdict, missing) in enumerate(reports, 1):
        trial_id = f"trial-{index}"
        trial = round_dir / trial_id
        trial.mkdir()
        trials.append({"id": trial_id, "part": trial_id, "challenge": "finish-ra", "persona": "rosa"})
        (trial / "report.md").write_text(
            f"# Report\n\n```text\nVERDICT: {verdict}\nMISSING FEATURES: {missing}\n"
            "FALSE READY: no\nEVIDENCE: none\n```\n", encoding="utf-8"
        )
    manifest = {"round": round_dir.name, "mode": "goal", "trials": trials}
    new_round.write_json(round_dir / "manifest.json", manifest)
    new_round.write_summary(round_dir / "summary.md", manifest)


@pytest.fixture
def scored_round(tmp_path, feature_set_file):
    round_dir = tmp_path / "round"
    round_dir.mkdir()
    new_round.write_json(round_dir / "feature-set.json", load(feature_set_file))
    return round_dir


PASS = ("PASS", "none")
FAIL = ("FAIL", "none")
BLOCKED = ("BLOCKED", "slot")


@pytest.mark.parametrize(("reports", "totals", "required", "goal_met"), [
    ([PASS] * 4, (4, 0, 0), 3, True),
    ([PASS, PASS, PASS, BLOCKED], (3, 0, 1), 3, True),
    ([PASS, PASS, PASS, ("BLOCKED", "facing, slot")], (3, 1, 0), 3, True),
    ([PASS, PASS, FAIL, BLOCKED], (2, 1, 1), 3, False),
    ([PASS, BLOCKED, BLOCKED, ("BLOCKED", "deburr")], (1, 0, 3), 1, True),
    ([BLOCKED] * 4, (0, 0, 4), 0, False),
])
def test_score_round_verdicts_and_goal(scored_round, reports, totals, required, goal_met):
    make_reports(scored_round, reports)
    summary = scored_round / "summary.md"
    with summary.open("a", encoding="utf-8") as stream:
        stream.write("\nAn orchestrator note.\n")
    for _ in range(2):
        run = cli("score_round.py", scored_round)
        assert run.returncode == 0, run.stderr

    result = load(scored_round / "verdicts.json")
    assert result["totals"] == dict(zip(("PASS", "FAIL", "BLOCKED"), totals, strict=True))
    assert result["non_blocked"] == totals[0] + totals[1]
    assert result["required_passes"] == required
    assert result["goal_met"] is goal_met
    reported_missing = {feature.strip() for _, missing in reports for feature in missing.split(",")}
    assert result["missing_features"] == sorted(reported_missing - {"none"})
    for (verdict, missing), trial in zip(reports, result["trials"], strict=True):
        listed = ["facing"] if missing == "facing, slot" else []
        assert trial["listed_missing_features"] == listed
        assert trial["reported_verdict"] == verdict
        assert trial["verdict"] == ("FAIL" if listed else verdict)

    text = summary.read_text(encoding="utf-8")
    assert text.count("| Trial | Challenge | Persona | Verdict | Missing features | False ready |") == 1
    assert f"{totals[2]} BLOCKED" in text
    assert f"{required} passes required" in text
    assert "ceil(0.75" in text
    assert "An orchestrator note." in text


@pytest.mark.parametrize(("artifact", "status", "finding", "false_ready"), [
    # Ready next to a leftover the job shows is intended; a hidden leftover or any blocker is false ready.
    ("setup-sheet.html", "<b>READY <span>TO RUN</span></b>", "<p>Coverage is disabled.</p>", False),
    ("setup-sheet.txt", "STATUS: READY TO RUN", "PART INCOMPLETE", False),
    # Stock left is never a false ready, shown in an artifact or only seen by the persona.
    ("setup-sheet.txt", "STATUS: READY TO RUN", "report:2 places with material left on the floor.", False),
    ("setup-sheet.txt", "STATUS: READY TO RUN", "report:Stock remains above the part mesh target surface.", False),
    ("program.ngc", "(STATUS: VERIFIED)", "report:Coverage is incomplete.", True),
    ("setup-sheet.txt", "STATUS: READY TO RUN", "report:The part is incomplete: a hole is not drilled.", True),
    ("setup-sheet.txt", "STATUS: READY", "Readiness: 1 blocker", True),
    ("setup-sheet.txt", "STATUS: POSTED - PART INCOMPLETE", "report:Coverage is disabled.", False),
    ("setup-sheet.txt", "STATUS: READY TO RUN", "report:No disabled coverage.", False),
    ("setup-sheet.txt", "STATUS: READY TO RUN", "report:The optional finish was disabled.", False),
    ("setup-sheet.txt", "Posted program verified against toolpaths", "PART INCOMPLETE", False),
])
def test_score_round_independently_checks_false_ready(scored_round, artifact, status, finding, false_ready):
    make_reports(scored_round, [PASS] * 4)
    trial = scored_round / "trial-1"
    report = trial / "report.md"
    if finding.startswith("report:"):
        report.write_text(finding.removeprefix("report:") + "\n\n" + report.read_text(encoding="utf-8"),
                          encoding="utf-8")
        finding = ""
    (trial / artifact).write_text(f"{status}\n{finding}\n", encoding="utf-8")
    run = cli("score_round.py", scored_round)
    assert run.returncode == 0, run.stderr
    result = load(scored_round / "verdicts.json")
    row = result["trials"][0]
    assert row["reported_verdict"] == "PASS"
    assert row["verdict"] == ("FAIL" if false_ready else "PASS")
    assert row["false_ready"] is false_ready
    assert (artifact in row["false_ready_evidence"]) is false_ready
    assert result["false_ready_count"] == int(false_ready)
    assert result["goal_met"] is not false_ready  # 3 of 4 passes is sufficient only with zero false ready.


def test_reported_false_ready_overrides_blocked(scored_round):
    make_reports(scored_round, [BLOCKED])
    trial = scored_round / "trial-1"
    (trial / "report.md").write_text(
        "VERDICT: BLOCKED\nMISSING FEATURES: slot\nFALSE READY: yes\nEVIDENCE: screens/verification.png\n",
        encoding="utf-8",
    )
    run = cli("score_round.py", scored_round)
    assert run.returncode == 0, run.stderr
    trial, = load(scored_round / "verdicts.json")["trials"]
    assert trial["verdict"] == "FAIL"
    assert trial["false_ready_evidence"] == ["screens/verification.png"]


def test_score_round_rejects_unnamed_blockers(scored_round):
    make_reports(scored_round, [("BLOCKED", "none")])
    run = cli("score_round.py", scored_round)
    assert run.returncode == 2
    assert "BLOCKED requires at least one missing feature ID" in run.stderr
    assert not (scored_round / "verdicts.json").exists()


def test_score_records_missing_program_and_runs_checker_with_explicit_stock(tmp_path):
    trial = tmp_path / "bracket-rosa"
    trial.mkdir()
    new_round.write_json(tmp_path / "manifest.json", {"trials": [
        {"id": trial.name, "part": "bracket", "challenge": "no-coolant", "part_spec": None},
    ]})
    result = cli("score_trial.py", trial)
    report = trial / "checks/score.json"
    assert result.returncode == 2, result.stderr
    assert load(report)["status"] == "NO_PROGRAM"
    assert load(report)["event_log"]["status"] == "UNAVAILABLE"

    (trial / "final.ngc").write_text("G21 G90\nG0 X0 Y0 Z5\nS9000 M3 M7\nG1 Z0 F100\nM2\n",
                                    encoding="utf-8")
    (trial / "draft.ngc").write_text("M2\n", encoding="utf-8")
    ambiguous = cli("score_trial.py", trial)
    assert ambiguous.returncode == 2
    assert "Name the final program(s)" in ambiguous.stderr

    result = cli("score_trial.py", trial, "final.ngc", "--stock=-60,-40,-27,60,40,0")
    assert result.returncode == 0, result.stderr
    score = load(report)
    assert score["checker"]["status"] == "PASS"
    assert score["simulator"]["final.ngc"]["status"] == "SKIPPED"
    checked, = load(trial / "checks/check-ngc.json")["results"]
    assert checked["stock_mm"] == [[-60, -40, -27], [60, 40, 0]]


def test_score_captures_and_summarizes_round_events_without_a_program(tmp_path, feature_set_file):
    source = tmp_path / "server-events"
    run = cli("new_round.py", "events", "--part", "bracket", "--seed", "42",
              "--output-root", tmp_path, "--feature-set", feature_set_file, "--server-event-dir", source)
    assert run.returncode == 0, run.stderr
    round_dir = Path(run.stdout.strip())
    trial = round_dir / load(round_dir / "manifest.json")["trials"][0]["id"]
    job = "74d2cc64-68c5-41ec-a6a4-1d4138681d76"
    lab = "lab-8ed2d708-18d3-494c-81d8-32befe23a7ba"
    fixtures = {
        job: [
            {"source": "server", "event": "op_refused"},
            {"source": "server", "event": "op_refused"},
            {"source": "client", "event": "refusal_shown"},
            {"source": "client", "event": "stuck_pending"},
        ],
        lab: [
            {"source": "client", "event": "seek_timeout"},
            {"source": "client", "event": "seek_timeout", "version": 2},
        ],
    }
    expected_logs = {}
    for session, records in fixtures.items():
        path = source / session / "events.jsonl"
        path.parent.mkdir(parents=True)
        complete = "".join(json.dumps({"version": 1, "ts_ms": 1700000000000, "job_id": session,
                                       "revision": 3, **record}) + "\n" for record in records)
        path.write_text(complete + '{"version":1,', encoding="utf-8")
        expected_logs[session] = complete

    # Re-scoring replaces snapshots instead of counting their contents twice.
    for _ in range(2):
        result = cli("score_trial.py", trial)
        assert result.returncode == 2, result.stderr
        assert load(trial / "checks/score.json")["event_log"] == {
            "scope": "round", "status": "CAPTURED", "refusals": 2, "stuck_pending": 1, "seek_timeouts": 1,
        }
    for session, expected in expected_logs.items():
        assert (round_dir / "events" / session / "events.jsonl").read_text(encoding="utf-8") == expected
    summary = (round_dir / "events/summary.md").read_text(encoding="utf-8")
    assert "| Operation refusals | Stuck-pending episodes | Seek timeouts |" in summary
    assert "| 2 | 1 | 1 |" in summary
    assert "(events/summary.md)" in (round_dir / "summary.md").read_text(encoding="utf-8")


def test_program_header_gives_the_stock_box_in_work_coordinates(tmp_path):
    corner = tmp_path / "corner.ngc"
    corner.write_text(
        "(PROGRAM Program O1001)\n"
        "(PROGRAM Z0 = stock top, X0 Y0 = front-left corner of stock)\n"
        "(PROGRAM Stock = 124.00 x 84.00 x 27.00 mm)\nG21\n"
    )
    assert score_trial.header_stock(corner) == ((0.0, 0.0, -27.0), (124.0, 84.0, 0.0))
    flipped = tmp_path / "flipped.ngc"
    flipped.write_text(
        "(PROGRAM Touch the stock face now up at Z2.000 mm, X0 Y0 = center of original blank)\n"
        "(PROGRAM Stock = 100.00 x 60.00 x 20.00 mm)\nG21\n"
    )
    assert score_trial.header_stock(flipped) == ((-50.0, -30.0, -18.0), (50.0, 30.0, 2.0))
    custom = tmp_path / "custom.ngc"
    custom.write_text("(PROGRAM Work zero at STEP model X0 Y0 Z0 mm)\n(PROGRAM Stock = 1.00 x 1.00 x 1.00 mm)\n")
    assert score_trial.header_stock(custom) is None


def test_match_setup_uses_offset_and_stock_dimensions(tmp_path):
    program = tmp_path / "final.ngc"
    program.write_text(
        "(PROGRAM Work offset = G59.2)\n"
        "(PROGRAM Stock = 124.00 x 84.00 x 26.00 mm)\nG21\n"
    )
    match = {"id": "bottom", "workOffset": "G59.2", "stockSize": [123.99, 84.01, 26.004]}
    wrong_offset = {**match, "id": "top", "workOffset": "G59"}
    wrong_size = {**match, "stockSize": [124, 84, 26.0101]}
    assert score_trial.match_setup(program, [wrong_offset, wrong_size, match]) == match
    with pytest.raises(ValueError, match="No setup matches"):
        score_trial.match_setup(program, [wrong_offset, wrong_size])
    with pytest.raises(ValueError, match="Multiple setups match"):
        score_trial.match_setup(program, [match, {**match, "id": "other"}])


@pytest.mark.parametrize("outcome", [
    "aligned", "skipped", "mismatch", "missing", "duplicate", "partial", "export-error", "replay-fail",
])
def test_score_aligns_and_replays_saved_job(tmp_path, monkeypatch, outcome):
    trial = tmp_path / "bracket-trial"
    trial.mkdir()
    job = trial / "bracket.chipwise.json"
    job.write_text("{}")
    step = tmp_path / "parts/round-bracket.step"
    new_round.write_json(tmp_path / "manifest.json", {"trials": [{
        "id": trial.name, "part": "bracket", "part_file": "parts/round-bracket.step",
        "challenge": "no-coolant", "part_spec": None,
    }]})
    top, bottom = [trial / name for name in ("top.ngc", "bottom.ngc")]
    top.write_text("(PROGRAM Work offset = G54)\n(PROGRAM Stock = 124.00 x 84.00 x 27.00 mm)\nG21\n")
    bottom_offset = "G54" if outcome == "duplicate" else "G55"
    bottom.write_text(f"(PROGRAM Work offset = {bottom_offset})\n"
                      "(PROGRAM Stock = 124.00 x 84.00 x 27.00 mm)\nG21\n")
    # Supply the programs out of order. The chain must use setup order.
    programs = [bottom] if outcome in ("skipped", "missing") else [bottom, top]
    alignment = trial / "checks/aligned"
    manifest = alignment / "alignment.json"
    setup_base = {"stockSize": [124, 84, 27], "stockMin": [-62, -42, -26], "stockMax": [62, 42, 1]}
    top_setup = {**setup_base, "id": "top", "index": 0, "workOffset": "G54", "stl": "top.stl"}
    bottom_setup = {**setup_base, "id": "bottom", "index": 1, "workOffset": "G55", "stl": "bottom.stl"}
    skip = {"id": "top", "index": 0, "skipped": True, "reason": "No toolpaths to post"}
    metrics = {"gougeMaxMm": 0.0, "authorizedGougeMaxMm": 0.125, "finalLeftoverMaxMm": 0.25}
    fit = {"status": "outsideExpectedBounds", "carried": {"min": [-63, -42, -26]}}
    calls = []

    def run(command, **kwargs):
        calls.append(command)
        if command[0] == sys.executable:
            report = {"verdict": "PASS", "results": [{} for _ in programs]}
            return subprocess.CompletedProcess(command, 0, json.dumps(report))
        if command[0] == "/custom/chipwise-cam":
            assert command[1:] == ["aligned-part", str(step), "--job", str(job), "--out", str(alignment)]
            if outcome == "export-error":
                return subprocess.CompletedProcess(command, 1, "", "Job SHA-256 does not match the supplied STEP")
            alignment.mkdir()
            (alignment / "bottom.stl").touch()
            if outcome != "skipped":
                (alignment / "top.stl").touch()
            new_round.write_json(manifest, {"setups": [
                skip if outcome == "skipped" else top_setup,
                {**bottom_setup, "workOffset": "G56"} if outcome == "mismatch" else bottom_setup,
            ]})
            return subprocess.CompletedProcess(command, 0, "", "")
        ordered = [bottom] if outcome == "skipped" else [top, bottom]
        assert outcome in ("aligned", "skipped", "partial", "replay-fail")
        assert command == ["/stub/chipwise-gcode", "sim-chain", *map(str, ordered),
                           "--machine", "generic-mill", "--alignment", str(manifest), "--json"]
        rows = [{
            "setupId": program.stem, "program": str(program),
            "status": "FAIL" if program == bottom and outcome == "replay-fail" else "PASS",
            "stockFit": fit if program == bottom and outcome != "skipped" else None,
            "summary": {"gougeMaxMm": 0.0, "authorizedGougeMaxMm": 0.125 if program == top else 0.0,
                        "perSetupLeftoverMaxMm": 16.0 if program == top else 0.25},
        } for program in ordered]
        json.dump({"summary": metrics, "perSetup": rows[:1] if outcome == "partial" else rows}, kwargs["stdout"])
        return subprocess.CompletedProcess(command, int(outcome == "replay-fail"), stderr="")

    monkeypatch.setattr(score_trial.subprocess, "run", run)
    monkeypatch.setattr(score_trial.shutil, "which", lambda name: {
        "chipwise-gcode": "/stub/chipwise-gcode", "/custom/chipwise-cam": "/custom/chipwise-cam",
    }.get(name))
    exit_code = score_trial.main([str(trial), *(program.name for program in programs),
                                 "--machine", "generic-mill", "--cam", "/custom/chipwise-cam"])
    report = load(trial / "checks/score.json")
    entry = report["simulator"][bottom.name]
    if outcome in ("aligned", "skipped", "replay-fail"):
        expected = (1, "FAIL") if outcome == "replay-fail" else (0, "PASS")
        assert (exit_code, report["status"]) == expected
        assert report["chain"]["skippedSetups"] == ([skip] if outcome == "skipped" else [])
        assert entry["setup_id"] == "bottom"
        assert entry["scope"] == "chained stock and part"
        assert {key: report[key] for key in metrics} == metrics
        assert entry["perSetupLeftoverMaxMm"] == 0.25
        if outcome != "skipped":
            assert entry["stockFit"] == fit
            assert report["simulator"][top.name]["perSetupLeftoverMaxMm"] == 16.0
        assert len(calls) == 3
    else:
        assert (exit_code, report["status"], entry["status"]) == (
            2, "ERROR", "ERROR" if outcome == "partial" else "UNALIGNED",
        )
        assert {
            "mismatch": "No setup matches", "export-error": "Job SHA-256",
            "missing": "Missing programs for setups top", "duplicate": "Multiple programs match setup top",
            "partial": "Invalid simulator chain report",
        }[outcome] in entry["message"]
        assert not metrics.keys() & report.keys()
        assert len(calls) == (3 if outcome == "partial" else 2)


def test_job_selection_requires_explicit_path_for_multiple_saved_jobs(tmp_path):
    job = tmp_path / "part.chipwise.json"
    job.touch()
    (tmp_path / "other.chipwise.json").touch()
    with pytest.raises(ValueError, match="--job"):
        score_trial.job_in(tmp_path, None)
    assert score_trial.job_in(tmp_path, job) == job
