#!/usr/bin/env python3
"""Check the downloaded LinuxCNC programs in a prepared CAM trial."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys

from new_round import HERE, ROOT, read_json, write_json


def programs_in(trial, names):
    if names:
        for name in names:
            if Path(name).name != name or Path(name).suffix.lower() != ".ngc":
                raise ValueError(f"Use the filename of a downloaded .ngc in the trial directory: {name}")
        programs = [trial / name for name in dict.fromkeys(names)]
        for program in programs:
            if not program.is_file():
                raise FileNotFoundError(program)
        return programs
    programs = sorted(path for path in trial.iterdir() if path.is_file() and path.suffix.lower() == ".ngc")
    if len(programs) > 1:
        raise ValueError("More than one .ngc is present. Name the final program(s) to score.")
    return programs


def box_arg(box):
    return ",".join(point_arg(point) for point in box)


def point_arg(point):
    return ",".join(str(coordinate) for coordinate in point)


def simulator_binary(explicit):
    if explicit is not None:
        return shutil.which(str(explicit.expanduser().resolve()))
    return (shutil.which("chipwise-gcode") or
            shutil.which(str(ROOT / "target/release/chipwise-gcode")) or
            shutil.which(str(ROOT / "target/debug/chipwise-gcode")))


def simulate(args, binary, output, program, stock):
    low, high = stock
    stock_input = str(args.sim_stock.resolve()) if args.sim_stock else f"{point_arg(low)}:{point_arg(high)}"
    machine = Path(args.machine).expanduser()
    profile = str(machine.resolve()) if machine.is_file() else args.machine
    command = [binary, "sim", str(program), "--machine", profile, "--stock", stock_input, "--json"]
    if args.sim_part:
        command.extend(("--part", str(args.sim_part.resolve())))
    report = output / f"{program.name}.sim.json"
    # The native output includes the motion timeline and can be much larger than the checker report.
    with report.open("w", encoding="utf-8") as stream:
        try:
            result = subprocess.run(command, stdout=stream, stderr=subprocess.PIPE, text=True,
                                    timeout=args.sim_timeout, check=False)
        except (OSError, subprocess.TimeoutExpired) as error:
            return {"status": "ERROR", "message": str(error), "command": command}
    status = {0: "PASS", 1: "FAIL"}.get(result.returncode, "ERROR")
    return {
        "status": status,
        "scope": "stock and part" if args.sim_part else "stock only",
        "exit_code": result.returncode,
        "command": command,
        "report": report.name if status != "ERROR" else None,
        "stderr": result.stderr if result.stderr else None,
    }


def score(args):
    trial = args.trial.expanduser().resolve()
    manifest = read_json(trial.parent / "manifest.json")
    assignment = next((row for row in manifest["trials"] if row["id"] == trial.name), None)
    if assignment is None:
        raise ValueError(f"{trial.name} is absent from the round manifest")
    programs = programs_in(trial, args.programs)
    output = trial / "checks"
    output.mkdir(exist_ok=True)
    if not programs:
        write_json(output / "score.json", {"status": "NO_PROGRAM", "programs": []})
        return output / "score.json", 2
    command = [
        sys.executable, str(HERE.parent / "check_ngc.py"), *map(str, programs),
        "--part", assignment["part"], "--challenge", assignment["challenge"], "--json",
    ]
    if assignment["part_spec"]:
        command.extend(("--part-spec", str(trial.parent / assignment["part_spec"])))
    stock = args.stock
    if args.sim_stock:
        sim_input = read_json(args.sim_stock)
        stock = box_arg((sim_input["min"], sim_input["max"]))
    if stock:
        command.append(f"--stock={stock}")
    if args.tool_table:
        command.extend(("--tool-table", str(args.tool_table.resolve())))
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    try:
        checker = json.loads(result.stdout)
    except json.JSONDecodeError:
        write_json(output / "score.json", {
            "status": "ERROR", "checker": {"command": command, "stderr": result.stderr,
                                          "exit_code": result.returncode},
        })
        return output / "score.json", 2
    write_json(output / "check-ngc.json", checker)
    binary = simulator_binary(args.simulator) if args.machine else None
    simulation = {}
    for program, row in zip(programs, checker["results"], strict=True):
        if binary:
            sim = simulate(args, binary, output, program, row["stock_mm"])
        else:
            sim = {"status": "SKIPPED", "message": (
                "No simulator machine supplied." if not args.machine else "chipwise-gcode executable unavailable."
            )}
        simulation[program.name] = sim
    statuses = {item["status"] for item in simulation.values()}
    status = checker["verdict"]
    if "FAIL" in statuses:
        status = "FAIL"
    elif status != "FAIL" and ("ERROR" in statuses or (args.machine and "SKIPPED" in statuses)):
        status = "ERROR"
    write_json(output / "score.json", {
        "status": status,
        "programs": [program.name for program in programs],
        "checker": {"status": checker["verdict"], "report": "check-ngc.json", "command": command,
                    "exit_code": result.returncode},
        "simulator": simulation,
    })
    return output / "score.json", {"PASS": 0, "FAIL": 1, "MANUAL": 2, "ERROR": 2}[status]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trial", type=Path)
    parser.add_argument("programs", nargs="*", metavar="program.ngc")
    stock = parser.add_mutually_exclusive_group()
    stock.add_argument("--stock", metavar="x0,y0,z0,x1,y1,z1", help="actual stock box in work coordinates")
    stock.add_argument("--sim-stock", type=Path, help="native simulator stock JSON with bounds and optional tools")
    parser.add_argument("--tool-table", type=Path, help="LinuxCNC tool table for check_ngc.py")
    parser.add_argument("--machine", help="run native simulation with this bundled profile ID or profile file")
    parser.add_argument("--simulator", type=Path, help="path to the native chipwise-gcode binary")
    parser.add_argument("--sim-part", type=Path, help="target STEP or STL already aligned to the program frame")
    parser.add_argument("--sim-timeout", type=int, default=300, help="maximum seconds per native simulation")
    args = parser.parse_args(argv)
    if (args.sim_stock or args.simulator or args.sim_part) and not args.machine:
        parser.error("--sim-stock, --simulator and --sim-part require --machine")
    if args.sim_timeout <= 0:
        parser.error("--sim-timeout must be positive")
    try:
        path, status = score(args)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(2, f"score_trial: {error}\n")
    print(path)
    return status


if __name__ == "__main__":
    raise SystemExit(main())
