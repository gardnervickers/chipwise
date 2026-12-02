import json
from pathlib import Path
import subprocess
import sys

import new_round
import score_trial


HERE = Path(__file__).resolve().parent


def cli(script, *args):
    return subprocess.run([sys.executable, HERE / script, *args], capture_output=True, text=True)


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def test_seeded_bracket_only_round_preserves_step_and_does_not_overwrite(tmp_path):
    arguments = ["--part", "bracket", "--seed", "42", "--output-root", tmp_path,
                 "--server-commit", "served-commit"]
    assignments = []
    for name in ("dry-a", "dry-b"):
        run = cli("new_round.py", name, *arguments)
        assert run.returncode == 0, run.stderr
        round_dir = Path(run.stdout.strip())
        manifest = load(round_dir / "manifest.json")
        assert manifest["server_commit"] == "served-commit"
        assert manifest["seed"] == 42
        assert Path(manifest["server_event_dir"]) == tmp_path / "server" / name / "jobs"
        trial, = manifest["trials"]
        assignments.append(trial)
        part = round_dir / trial["part_file"]
        assert part.read_bytes() == (new_round.SAMPLES / "bracket.step").read_bytes()
        brief = (round_dir / trial["id"] / "brief.md").read_text(encoding="utf-8")
        assert str(part) in brief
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


def test_score_captures_and_summarizes_round_events_without_a_program(tmp_path):
    source = tmp_path / "server-events"
    run = cli("new_round.py", "events", "--part", "bracket", "--seed", "42",
              "--output-root", tmp_path, "--server-event-dir", source)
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
