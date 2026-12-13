"""Convert plate_plan's engine Job to the Workbench File → Open format."""

import argparse
import hashlib
import json
from pathlib import Path


def draft_for_plate(job):
    stock = job["stock"]
    if stock["kind"] != "relative":
        raise ValueError("Expected the plate recipe's relative stock")
    setups = job["setups"]
    if len(setups) != 1 or setups[0].get("rotary_axis") is not None:
        raise ValueError("Expected one non-rotary setup")
    if job["post_options"].get("work_offset") or job["post_options"].get("coolant"):
        raise ValueError("Specify work offsets on the setup and coolant on the job")
    if job.get("rigidTap"):
        raise ValueError("Specify rigid tapping through machine_overrides.rigidTap")

    settings = {
        "material": job["material"],
        "machine": {**job["machine_overrides"], "profileId": job["machine"]},
        "post": job["postprocessor"],
        "coolant": job["coolant"],
        "stock": {
            "mode": "offset",
            "perSide": dict(
                zip(
                    ("minX", "maxX", "minY", "maxY"),
                    (stock["xMin"], stock["xMax"], stock["yMin"], stock["yMax"]),
                )
            ),
            "bottom": stock["zMin"],
            "top": stock["zMax"],
        },
        "prefs": job["prefs"],
        "tools": job["tools"],
        "simulation": {
            "tolerance": job["finish_tolerance_mm"],
            "accuracy": job.get("stock_accuracy", "normal"),
        },
    }
    if "workholding" in job:
        settings["workholding"] = job["workholding"]

    fixtures = job["fixtures"]
    if fixtures == []:
        fixtures = {"items": []}
    if not isinstance(fixtures, dict):
        raise TypeError("Expected empty fixtures or a Workbench fixture configuration")
    setup = setups[0]
    setup_settings = {}
    if setup.get("vise") is not None:
        setup_settings["vise"] = setup["vise"]
    if setup.get("fixture_clearance") is not None:
        setup_settings["fixtureClearance"] = setup["fixture_clearance"]

    return {
        "engine": job,
        "settings": settings,
        "fixtures": fixtures,
        "setup_settings": {setup["id"]: setup_settings} if setup_settings else {},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("job", type=Path, help="Raw engine JSON from plate_plan")
    parser.add_argument("step", type=Path, help="Original STEP for this job")
    parser.add_argument("output", type=Path, help="Path for the .chipwise.json file")
    args = parser.parse_args()
    try:
        job = json.loads(args.job.read_text())
        sha256 = hashlib.sha256(args.step.read_bytes()).hexdigest()
        if job["step"]["sha256"] != sha256:
            raise ValueError("STEP bytes do not match the job fingerprint")
        draft = draft_for_plate(job)
        with args.output.open("x") as output:
            json.dump(draft, output, indent=2, allow_nan=False)
            output.write("\n")
    except (TypeError, KeyError, ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
