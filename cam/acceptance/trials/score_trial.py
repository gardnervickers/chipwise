#!/usr/bin/env python3
"""Check the downloaded LinuxCNC programs in a prepared CAM trial."""

import argparse
from decimal import Decimal, InvalidOperation
import json
from pathlib import Path
import shutil
import subprocess
import sys
import re
import tempfile

from new_round import HERE, ROOT, SAMPLES, read_json, write_json


HEADER_STOCK = re.compile(r"\((?:PROGRAM )?Stock = (\d+(?:\.\d+)?) x (\d+(?:\.\d+)?) x (\d+(?:\.\d+)?) mm\)")
HEADER_OFFSET = re.compile(r"\((?:PROGRAM )?Work offset = (G5[4-9]|G59\.[123])\)")
HEADER_ORIGIN = re.compile(
    r"\(PROGRAM (?:Z0 = (?:stock top|the stock face now up)|Touch (?:stock top|the stock face now up) at Z(-?[0-9.]+) mm), "
    r"X0 Y0 = (front-left corner|front-right corner|back-left corner|back-right corner|center) of (?:stock|original blank)\)"
)
CORNER_MIN = {
    "front-left corner": (0.0, 0.0), "front-right corner": (1.0, 0.0),
    "back-left corner": (0.0, 1.0), "back-right corner": (1.0, 1.0), "center": (0.5, 0.5),
}


def header_comments(program):
    with program.open(encoding="utf-8-sig", errors="replace") as lines:
        for line in lines:
            line = line.strip()
            if not line or line == "%":
                continue
            if not line.startswith("("):
                break
            yield line


def header_stock(program):
    """Return the stock box in work coordinates from the post's header comments."""
    size = origin = None
    for line in header_comments(program):
        size = size or HEADER_STOCK.search(line)
        origin = origin or HEADER_ORIGIN.search(line)
    if not (size and origin):
        return None
    length, width, height = (float(value) for value in size.groups())
    top = float(origin.group(1) or 0.0)
    fx, fy = CORNER_MIN[origin.group(2)]
    low = (0.0 - fx * length, 0.0 - fy * width, top - height)
    return low, (low[0] + length, low[1] + width, top)


def match_setup(program, setups):
    offset = size = None
    for line in header_comments(program):
        offset = offset or HEADER_OFFSET.search(line)
        size = size or HEADER_STOCK.search(line)
    if not (offset and size):
        raise ValueError("Program header must include Work offset and Stock dimensions")
    wcs = offset.group(1)
    dimensions = tuple(map(Decimal, size.groups()))
    matches = [
        setup for setup in setups
        if setup["workOffset"] == wcs and len(setup["stockSize"]) == 3
        and all(abs(actual - Decimal(str(expected))) <= Decimal("0.01")
                for actual, expected in zip(dimensions, setup["stockSize"]))
    ]
    if len(matches) != 1:
        reason = "No setup matches" if not matches else "Multiple setups match"
        raise ValueError(f"{reason} program header {wcs} with stock {' x '.join(size.groups())} mm")
    return matches[0]


def capture_round_events(round_dir, source_dir):
    destination = round_dir / "events"
    destination.mkdir(exist_ok=True)
    if source_dir is not None:
        for source in Path(source_dir).glob("*/events.jsonl"):
            target = destination / source.parent.name / source.name
            if source == target:
                continue
            # A live append may be in progress. Keep only complete JSONL records.
            data = source.read_bytes()
            end = data.rfind(b"\n") + 1
            if not end:
                continue
            target.parent.mkdir(exist_ok=True)
            with tempfile.TemporaryDirectory(dir=target.parent) as temporary:
                snapshot = Path(temporary) / target.name
                snapshot.write_bytes(data[:end])
                snapshot.replace(target)

    event_types = {
        ("server", "op_refused"): "refusals",
        ("client", "stuck_pending"): "stuck_pending",
        ("client", "seek_timeout"): "seek_timeouts",
    }
    counts = dict.fromkeys(event_types.values(), 0)
    records = 0
    for snapshot in destination.glob("*/events.jsonl"):
        with snapshot.open("rb") as stream:
            for line in stream:
                try:
                    event = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(event, dict) or event.get("version") != 1:
                    continue
                records += 1
                source, kind = event.get("source"), event.get("event")
                if isinstance(source, str) and isinstance(kind, str):
                    name = event_types.get((source, kind))
                    if name:
                        counts[name] += 1

    text = "No version 1 event records were captured.\n"
    if records:
        text = (
            "| Operation refusals | Stuck-pending episodes | Seek timeouts |\n"
            "| --- | --- | --- |\n"
            f"| {counts['refusals']} | {counts['stuck_pending']} | {counts['seek_timeouts']} |\n"
        )
    (destination / "summary.md").write_text(f"# Round workbench events\n\n{text}", encoding="utf-8")
    return {"scope": "round", "status": "CAPTURED" if records else "UNAVAILABLE", **counts}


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


def find_binary(name, explicit):
    if explicit is not None:
        return shutil.which(str(explicit.expanduser().resolve()))
    return (shutil.which(name) or
            shutil.which(str(ROOT / "target/release" / name)) or
            shutil.which(str(ROOT / "target/debug" / name)))


def simulator_binary(explicit):
    return find_binary("chipwise-gcode", explicit)


def job_in(trial, explicit):
    if explicit is not None:
        return explicit.expanduser().resolve()
    jobs = [path for path in trial.glob("*.chipwise.json") if path.is_file()]
    if len(jobs) > 1:
        raise ValueError("More than one *.chipwise.json is present. Select the trial job with --job.")
    return jobs[0] if jobs else None


def aligned_setups(args, assignment, round_dir, job, output):
    binary = find_binary("chipwise-cam", args.cam)
    if not binary:
        raise ValueError("chipwise-cam executable unavailable. Supply --cam.")
    if assignment.get("part_file"):
        step = round_dir / assignment["part_file"]
    elif assignment["part"] == "challenge":
        step = (round_dir / assignment["part_spec"]).with_suffix(".step")
    else:
        step = SAMPLES / f"{assignment['part']}.step"
    command = [binary, "aligned-part", str(step), "--job", str(job), "--out", str(output)]
    result = subprocess.run(command, capture_output=True, text=True, timeout=args.sim_timeout, check=False)
    if result.returncode:
        raise ValueError(result.stderr.strip() or f"chipwise-cam exited with status {result.returncode}")
    setups = read_json(output / "alignment.json")["setups"]
    if not isinstance(setups, list):
        raise ValueError("alignment.json must contain a setups list")
    return setups


def simulate(args, binary, output, program, stock, part):
    low, high = stock
    stock_input = str(args.sim_stock.resolve()) if args.sim_stock else f"{point_arg(low)}:{point_arg(high)}"
    machine = Path(args.machine).expanduser()
    profile = str(machine.resolve()) if machine.is_file() else args.machine
    command = [binary, "sim", str(program), "--machine", profile, "--stock", stock_input, "--json"]
    if part:
        command.extend(("--part", str(part)))
    report = output / f"{program.name}.sim.json"
    # The native output includes the motion timeline and can be much larger than the checker report.
    with report.open("w", encoding="utf-8") as stream:
        try:
            result = subprocess.run(command, stdout=stream, stderr=subprocess.PIPE, text=True,
                                    timeout=args.sim_timeout, check=False)
        except (OSError, subprocess.TimeoutExpired) as error:
            return {"status": "ERROR", "message": str(error), "command": command}
    status = {0: "PASS", 1: "FAIL"}.get(result.returncode, "ERROR")
    simulation = {
        "status": status,
        "scope": "stock and part" if part else "stock only",
        "exit_code": result.returncode,
        "command": command,
        "report": report.name if status != "ERROR" else None,
        "stderr": result.stderr if result.stderr else None,
    }
    if status != "ERROR":
        try:
            summary = read_json(report)["summary"]
            simulation.update({key: summary[key] for key in (
                "gougeMaxMm", "leftoverMaxMm", "leftoverInScopeMaxMm",
            )})
        except (OSError, ValueError, KeyError, TypeError) as error:
            simulation.update(status="ERROR", message=f"Invalid simulator summary: {error}")
    return simulation


def score(args):
    trial = args.trial.expanduser().resolve()
    manifest = read_json(trial.parent / "manifest.json")
    assignment = next((row for row in manifest["trials"] if row["id"] == trial.name), None)
    if assignment is None:
        raise ValueError(f"{trial.name} is absent from the round manifest")
    programs = programs_in(trial, args.programs)
    job = job_in(trial, args.job)
    output = trial / "checks"
    output.mkdir(exist_ok=True)
    event_log = capture_round_events(trial.parent, manifest.get("server_event_dir"))
    if not programs:
        write_json(output / "score.json", {"status": "NO_PROGRAM", "programs": [], "event_log": event_log})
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
            "event_log": event_log,
        })
        return output / "score.json", 2
    write_json(output / "check-ngc.json", checker)
    binary = simulator_binary(args.simulator) if args.machine else None
    alignment_dir = output / "aligned"
    setups = None
    alignment_error = None
    if args.machine and job and not args.sim_part:
        try:
            setups = aligned_setups(args, assignment, trial.parent, job, alignment_dir)
        except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
            alignment_error = f"Part alignment failed: {error}"

    simulation = {}
    for program, row in zip(programs, checker["results"], strict=True):
        if alignment_error:
            simulation[program.name] = {"status": "UNALIGNED", "message": alignment_error}
            continue
        setup = None
        part = args.sim_part.expanduser().resolve() if args.sim_part else None
        box = None
        if setups is not None:
            try:
                setup = match_setup(program, setups)
                part = alignment_dir / setup["stl"]
                if not part.is_file():
                    raise ValueError(f"Missing aligned STL for setup {setup['id']}: {part}")
                box = (setup["stockMin"], setup["stockMax"])
            except (OSError, ValueError, KeyError, TypeError, InvalidOperation) as error:
                simulation[program.name] = {"status": "UNALIGNED", "message": str(error)}
                continue
        if binary:
            if not stock and setup is None:
                box = header_stock(program)
            sim = simulate(args, binary, output, program, row["stock_mm"] if stock or not box else box, part)
            if box and not stock:
                sim["stock_source"] = "aligned setup" if setup else "program header"
        else:
            sim = {"status": "SKIPPED", "message": (
                "No simulator machine supplied." if not args.machine else "chipwise-gcode executable unavailable."
            )}
        if setup:
            sim["setup_id"] = setup["id"]
        simulation[program.name] = sim
    statuses = {item["status"] for item in simulation.values()}
    status = checker["verdict"]
    if "FAIL" in statuses:
        status = "FAIL"
    elif status != "FAIL" and (statuses & {"ERROR", "UNALIGNED"} or (args.machine and "SKIPPED" in statuses)):
        status = "ERROR"
    write_json(output / "score.json", {
        "status": status,
        "programs": [program.name for program in programs],
        "checker": {"status": checker["verdict"], "report": "check-ngc.json", "command": command,
                    "exit_code": result.returncode},
        "simulator": simulation,
        "event_log": event_log,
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
    parser.add_argument("--job", type=Path, help="saved CAM job (default: the trial's sole *.chipwise.json)")
    parser.add_argument("--cam", type=Path, help="path to the native chipwise-cam binary for part alignment")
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
