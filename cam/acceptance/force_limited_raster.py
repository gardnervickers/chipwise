"""Replay fixed-feed candidate paths against a selectable synthetic force law.

This fixture certifies complete constant-depth, full-span raster rows only.
Each force law supplies its own metric and continuous bound for that geometry.
"""
import argparse
from dataclasses import dataclass
from engagement_force import SectorFluxPeak, SpecificEnergy, StraightFluteShear
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile

RADIUS = 3.0
DEPTH = 2.0
WIDTH = 9.0
LENGTH = 20.0
STOCK = {"min": {"x": 0, "y": 0, "z": -4}, "max": {"x": LENGTH, "y": WIDTH, "z": 0}}
TOOL = {"shape": "flat", "radius": RADIUS, "fluteLength": 8}


def native_bin_dir():
    root = Path(__file__).resolve().parents[2]
    return root / os.environ.get("CARGO_TARGET_DIR", "target") / "release"


def raster(step):
    if not math.isfinite(step) or step <= 0:
        raise ValueError("raster stepover must be positive and finite")
    left, right = -5.0, LENGTH + 5.0
    rows = math.ceil(WIDTH / step)
    y = step - RADIUS
    code = ["(Chipwise synthetic force model fixture)", "G21 G90 G17 G94 G54 G61", "S5000 M3",
            "G0 Z5", f"G0 X{left} Y{y}", "G1 Z-2 F600"]
    for row in range(rows):
        if row:
            code.append(f"G1 Y{min(WIDTH, (row + 1) * step) - RADIUS}")
        code.append(f"G1 X{right if row % 2 == 0 else left}")
    return "\n".join([*code, "G0 Z5", "M5", "M2", ""])


def continuous_bound(segments, law=StraightFluteShear(), prescribed=None):
    """Check the fixture geometry and bound the force everywhere on its rows.

    Each completed full-span row leaves a straight wall at y + R. Clipping
    that wall at the ends of the stock can only shorten the active arc.
    """
    row_bound = getattr(law, "row_bound", None)
    if not callable(row_bound):
        raise ValueError(f"{law.name} has no continuous row force bound")
    cleared_y = 0.0
    peak = 0.0
    for seg in segments:
        x0, y0, z0 = seg["start_work"]
        x1, y1, z1 = seg["end_work"]
        if (seg.get("tool") is not None or seg.get("tool_length_offset") is not None
                or seg.get("work_offset") != "G54" or seg["start_machine"] != seg["start_work"]
                or seg["end_machine"] != seg["end_work"]):
            raise ValueError("raster proof requires its fixed cutter and work frame")
        if seg["kind"] not in ("rapid", "feed"):
            raise ValueError("The raster fixture accepts straight moves only")
        if min(z0, z1) >= 0 or max(x0, x1) < -RADIUS or min(x0, x1) > LENGTH + RADIUS:
            continue
        full_span = min(x0, x1) <= -RADIUS and max(x0, x1) >= LENGTH + RADIUS
        if seg["kind"] != "feed" or z0 != -DEPTH or z1 != -DEPTH or y0 != y1 or not full_span:
            raise ValueError(f"Line {seg['line']} cuts outside the supported full-span raster geometry")
        if y0 - RADIUS > cleared_y:
            raise ValueError(f"Line {seg['line']} leaves a strip of required stock")
        advance = max(0.0, y0 + RADIUS - cleared_y)
        if prescribed is not None and (seg.get("feed_mm_min"), seg.get("spindle_rpm")) != prescribed:
            raise ValueError(f"Line {seg['line']} changes the prescribed cutting feed or RPM")
        force = row_bound(seg, TOOL, advance, DEPTH)
        if not math.isfinite(force) or force < 0:
            raise ValueError("invalid force bound")
        peak = max(peak, force)
        cleared_y = min(WIDTH, max(cleared_y, y0 + RADIUS))
    if cleared_y < WIDTH:
        raise ValueError("The posted rows leave required stock")
    return peak


@dataclass(frozen=True)
class Check:
    sampled_n: float
    bound_n: float
    line: int
    metric: str

    def accepted(self, limit_n, metric):
        if metric != self.metric:
            raise ValueError(f"Budget requires {metric}, model computes {self.metric}")
        if not math.isfinite(limit_n) or limit_n <= 0:
            raise ValueError("force budget must be positive and finite")
        return max(self.bound_n, self.sampled_n) <= limit_n


def sampled_readings(executable, moves, samples):
    # Keep the stock index in one native process. Batching bounds the amount
    # of sector geometry resident in either process for fine angular grids.
    def exchange(process, packet):
        process.stdin.write(json.dumps(packet) + "\n")
        process.stdin.flush()
        reply = json.loads(process.stdout.readline())
        if "error" in reply:
            raise ValueError(reply["error"])
        return reply

    with subprocess.Popen([executable], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as process:
        try:
            ready = exchange(process, {"stock": STOCK, "moves": moves, "settings": {"angularStepDeg": 0.5}})
            if ready.get("ready") is not True:
                raise ValueError("engagement program failed to register")
            for i in range(0, len(samples), 64):
                batch = samples[i:i+64]
                result = exchange(process, {"samples": batch})["results"]
                yield from zip(batch, result, strict=True)
        finally:
            process.stdin.close()
            process.stdout.close()
        if process.wait():
            raise ValueError("engagement replay failed")


def verify(text, binaries, directory, *, law=StraightFluteShear(), prescribed=None):
    program = directory / "candidate.ngc"
    program.write_text(text)
    readback = json.loads(subprocess.check_output(
        [binaries / "chipwise-gcode", "interpret", program, "--json"]))["program"]
    if not readback["program_ended"] or readback["diagnostics"]:
        raise ValueError(f"Unexpected readback diagnostics: {readback['diagnostics']}")
    for event in readback["events"]:
        if event["kind"] in ("tool_change", "tool_length_offset_change") or (
                event["kind"] == "path_control" and event.get("code") not in ("G61", "G61.1")):
            raise ValueError("raster proof requires its fixed cutter and ideal straight motions")
    segments = readback["segments"]
    bound = continuous_bound(segments, law, prescribed)
    moves, samples = [], []
    for i, seg in enumerate(segments):
        a, b = seg["start_work"], seg["end_work"]
        moves.append({"from": a, "to": b, "kind": "rapid" if seg["kind"] == "rapid" else "cut",
                      "tool": TOOL, "dir": 1})
        steps = max(1, math.ceil(math.dist(a, b) / 0.25))
        samples.extend({"index": i, "fraction": k / steps, "detail": law.requires_detail}
                       for k in range(steps + 1))
    peak, line = 0.0, 0
    for query, reading in sampled_readings(binaries / "chipwise-engagement", moves, samples):
        seg = segments[query["index"]]
        try:
            force = law.evaluate(reading, seg, TOOL)
        except ValueError as e:
            raise ValueError(f"Line {seg['line']}: {e}") from e
        if not math.isfinite(force) or force < 0:
            raise ValueError("force law returned an invalid sample")
        if force > peak:
            peak, line = force, seg["line"]
    return Check(peak, bound, line, law.metric)


def raster_candidates():
    for step in (3.0, 1.5, 0.75):
        yield f"{step:.2f} mm stepover", raster(step)


@dataclass(frozen=True)
class Attempt:
    label: str
    program: str
    check: Check | None
    accepted: bool
    reason: str = ""


def try_strategy(strategy, law, limit_n, metric, binaries, directory):
    """Evaluate (label, posted program) candidates from an injected strategy.

    Each verifier starts from the same stock. A strategy can propose different
    geometry; this experiment can certify only its verified full-span rows.
    """
    if metric != law.metric:
        raise ValueError(f"Budget requires {metric}, model computes {law.metric}")
    if not math.isfinite(limit_n) or limit_n <= 0:
        raise ValueError("force budget must be positive and finite")
    for label, code in strategy():
        try:
            check = verify(code, binaries, directory, law=law, prescribed=(600.0, 5000.0))
        except ValueError as error:
            yield Attempt(label, code, None, False, str(error))
            continue
        accepted = check.accepted(limit_n, metric)
        yield Attempt(label, code, check, accepted)
        if accepted:
            return


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--limit-n", type=float, default=100.0)
    laws = {law.name: law for law in (StraightFluteShear(), SpecificEnergy(), SectorFluxPeak())}
    parser.add_argument("--force-law", choices=laws, default="straight-shear")
    metrics = {"peak": StraightFluteShear.metric, "mean": SpecificEnergy.metric}
    parser.add_argument("--metric", choices=metrics, default="peak")
    parser.add_argument("--bin-dir", type=Path, default=native_bin_dir())
    parser.add_argument("--output", type=Path, help="save the accepted fixture G-code for offline replay")
    args = parser.parse_args()
    law, metric = laws[args.force_law], metrics[args.metric]
    if metric != law.metric:
        parser.error(f"{law.name} computes {law.metric}. Select a matching budget metric.")
    if not math.isfinite(args.limit_n) or args.limit_n <= 0:
        parser.error("specify a positive finite force budget")
    print(f"Synthetic {law.name} fixture, {metric}. Feed 600 mm/min, spindle 5000 rpm.")
    with tempfile.TemporaryDirectory() as tmp:
        for attempt in try_strategy(
                raster_candidates, law, args.limit_n, metric, args.bin_dir, Path(tmp)):
            check = attempt.check
            if check is None:
                print(f"{attempt.label}, unverified: {attempt.reason}")
                continue
            print(f"{attempt.label}, sampled {check.sampled_n:.2f} N at line {check.line}, "
                  f"analytic bound {check.bound_n:.2f} N, {'accepted' if attempt.accepted else 'over budget'}")
            if attempt.accepted:
                if args.output:
                    with args.output.open("x") as output:
                        output.write(attempt.program)
                return 0
    print("No candidate met the budget.")
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
