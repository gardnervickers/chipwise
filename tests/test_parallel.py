"""Worker processes give the same results, in the same order and with the same errors, as running in turn."""
import concurrent.futures
import json
import os
from pathlib import Path

import pytest

from mymill_feeds import parallel
from mymill_feeds.recipe_cli import main as recipe_main
from mymill_feeds.workspace_cli import calculate_batch


def _square_unless_three(value):
    if value == 3:
        raise ValueError(f"no square for {value}")
    return value * value


def test_results_keep_the_order_of_their_tasks():
    assert parallel.run_in_order(_square_unless_three, [(5,), (1,), (4,), (2,)], workers=2) == [25, 1, 16, 4]


def test_tasks_run_in_worker_processes():
    assert os.getpid() not in parallel.run_in_order(os.getpid, [(), ()], workers=2)
    assert parallel.run_in_order(os.getpid, [(), ()], workers=1) == [os.getpid()] * 2


@pytest.mark.parametrize("workers", [1, 2])
def test_a_failing_task_raises_its_own_error(workers):
    with pytest.raises(ValueError, match="no square for 3"):
        parallel.run_in_order(_square_unless_three, [(1,), (2,), (3,), (4,)], workers=workers)


def test_tasks_run_here_when_workers_cannot_start(monkeypatch):
    def refuse(*args, **kwargs):
        raise OSError("no processes")

    monkeypatch.setattr(concurrent.futures, "ProcessPoolExecutor", refuse)
    assert parallel.run_in_order(_square_unless_three, [(2,), (4,)], workers=2) == [4, 16]


def _request(**changes):
    request = {
        "strategy": "adaptive2d", "aggressiveness": 50, "max_doc_mm": 3, "max_woc_mm": 1.27,
        "material": "aluminum", "machine_profile": "mymill",
        "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                 "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25}},
    }
    request.update(changes)
    return request


def test_a_batch_in_workers_matches_the_batch_calculated_in_turn():
    jobs = [
        {"id": "a", "fingerprint": "fa", "revision": "1", "request": _request()},
        {"id": "b", "fingerprint": "fb", "revision": "1", "request": _request(aggressiveness=90)},
        {"id": "too deep", "fingerprint": "fc", "revision": "1", "request": _request(max_doc_mm=100,min_doc_mm=100)},
        {"id": "c", "fingerprint": "fd", "revision": "2", "request": _request(material="steel_1018")},
    ]
    in_turn = calculate_batch(jobs, workers=1)
    assert json.dumps(calculate_batch(jobs, workers=2)) == json.dumps(in_turn)
    assert [row["id"] for row in in_turn] == ["a", "b", "too deep", "c"]
    assert not in_turn[2]["payload"]["ok"] and in_turn[3]["payload"]["ok"]


def test_recipes_in_workers_match_recipes_calculated_in_turn(tmp_path: Path):
    library = tmp_path / "tools.json"
    library.write_text(json.dumps({"data": [
        {"description": "1/4in 3 flute", "type": "flat end mill", "unit": "inches", "GRADE": "carbide",
         "geometry": {"DC": 0.25, "LCF": 0.75, "NOF": 3, "LB": 0.85}},
        {"description": "1/8in 2 flute", "type": "flat end mill", "unit": "inches", "GRADE": "carbide",
         "geometry": {"DC": 0.125, "LCF": 0.375, "NOF": 2, "LB": 0.5}},
    ]}))
    outputs = []
    for workers in ("1", "2"):
        output = tmp_path / f"recipes-{workers}.json"
        assert recipe_main(["--input", str(library), "--output", str(output), "--material", "aluminum",
                            "--strategy", "adaptive_roughing", "--strategy", "profile_finishing",
                            "--restarts", "4", "--workers", workers]) == 0
        outputs.append(output.read_bytes())
    assert outputs[0] == outputs[1]
    assert [len(tool["recipes"]) for tool in json.loads(outputs[0])["tools"]] == [2, 2]
