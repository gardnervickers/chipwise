"""Compare the five geometry study JSONL files from the working directory."""

import csv
import json
import sys
from pathlib import Path

POLICIES = {
    "axial": "geometry-axial",
    "slope": "geometry",
    "diverse": "geometry-diverse",
    "six": "geometry-six",
    "exhaustive": "geometry-all",
}


def load(stem):
    results = {}
    for line in Path(stem + ".jsonl").read_text().splitlines():
        job = json.loads(line)
        key = job["part"], job["tool"], job["target_mm"]
        if key in results:
            raise ValueError(f"Duplicate job {key} in {stem}")
        results[key] = job
    return results


def label(winner):
    if not winner:
        return "none"
    return winner["frame"] + ("+" if winner["reserve"] else "")


def compare():
    runs = {name: load(stem) for name, stem in POLICIES.items()}
    reference = runs["exhaustive"]
    if len(reference) != 36 or any(run.keys() != reference.keys() for run in runs.values()):
        raise ValueError("Expected the same 36 jobs in every run")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        "part tool target_um policy proposed planned checked errors winner peak_um "
        "machine_s penalty_pct elapsed_ms".split()
    )
    for key, oracle in reference.items():
        part, tool, target = key
        best = oracle["winner"]
        for name, run in runs.items():
            job = run[key]
            choice = job.get("winner")
            penalty = peak = seconds = None
            if choice:
                if not best or not any(
                    label(a) == label(choice) and a.get("pass")
                    and abs(a["machine_s"] - choice["machine_s"]) < 1e-6
                    for a in oracle["attempts"]
                ):
                    raise ValueError(f"{name} selected an unconfirmed candidate for {key}")
                seconds = round(choice["machine_s"], 6)
                penalty = round(100 * (choice["machine_s"] / best["machine_s"] - 1), 5)
                peak = round(1000 * choice["peak_mm"], 5)
            errors = int("error" in job) + sum("error" in a for a in job.get("attempts", []))
            writer.writerow([
                part, tool, target * 1000, name, " ".join(job.get("proposal", [])),
                job.get("planned", 0), job.get("checked", 0), errors, label(choice),
                peak, seconds, penalty, round(job.get("elapsed_ms", 0), 3),
            ])


if __name__ == "__main__":
    compare()
