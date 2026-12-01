import json
from pathlib import Path
import subprocess
import sys

import new_round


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
