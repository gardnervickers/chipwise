#!/usr/bin/env python3
"""Run the production S5 replay with flow entry acceptance.

Build the receipt-only extension from the Run 49 production pin source tree
under the project Nix shell. The extension observes the decoded replay that
supplies the original motion and entry checks. Build prints the executable
path. Run writes the original pin receipt and the flow verdict.
"""

import argparse
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys


PIN_MODULE = "crates/chipwise-cam/src/engine/roughing/tests/section_dump.rs"
PIN_TEST = "engine::roughing::tests::section_dump::s5_after_camcheck"
ENTRY_BUDGET = re.compile(r"L\d+ exceeded kernel entry count or time")
ENTRY_ENDPOINT = re.compile(r"L\d+ missing source ramp ending at (\[.*\])")
SCOPE_DIAGNOSTIC = re.compile(
    r"L(\d+) (?:missing from posted cutting and entries|missing horizontal floor cutting)"
)
ENTRY_GAP_REASONS = {"no_legal_helix_in_centre_domain", "engagement_limited_slot"}
RECEIPT_HOOK = '    result["cut_chord_coverage"] = json!(cut_coverage.finish(&replay));'
FLOOR_GUARD = '''                    [from, to]
                        .iter()
                        .all(|point| (point.z - section.level.depth).abs() <= DEPTH_MATCH_MM),'''
SLOT_GUARD = '''                    [from, to].iter().all(|point| {
                        (point.z - section.level.depth).abs() <= DEPTH_MATCH_MM
                    }) || file.slot_pass_tags.iter().any(|slot| {
                        (slot.first_chord..=slot.last_chord).contains(&index)
                            && (section.level.depth..section.level.top).contains(&slot.depth_mm)
                            && [from, to].iter().all(|point| {
                                (point.z - slot.depth_mm).abs() <= DEPTH_MATCH_MM
                            })
                    }),'''
SLOT_TAG = '''#[derive(Deserialize)]
struct FlowSlotPass {
    first_chord: usize,
    last_chord: usize,
    depth_mm: f64,
}

#[derive(Deserialize)]
struct AfterFile {
    #[serde(default)]
    slot_pass_tags: Vec<FlowSlotPass>,'''
SAFETY_EVIDENCE = r'''
    let metrics = replay.measure(&case, REPLAY_SPACING).unwrap();
    let posted_entries: std::collections::BTreeSet<_> = replay.sweep.motion.origins.iter()
        .zip(&replay.commanded_rapid)
        .filter(|(origin, rapid)| !**rapid && matches!(origin.kind, MoveKind::Ramp | MoveKind::Plunge))
        .map(|(origin, _)| (origin.span, origin.item))
        .collect();
    let missing_entries: Vec<_> = entry_origins.keys()
        .filter(|key| !posted_entries.contains(key))
        .map(|key| (sources[key], chords[key].1))
        .collect();
    let mut rapid_lines = std::collections::BTreeSet::new();
    let mut rapid_distance_mm = 0.0;
    for ((origin, rapid), &line) in replay.sweep.motion.origins.iter()
        .zip(&replay.commanded_rapid).zip(&replay.physical_lines)
    {
        if *rapid {
            rapid_lines.insert(line);
            rapid_distance_mm += origin.from.tip.distance(origin.to.tip);
        }
    }
    result["flow_safety_evidence"] = json!({
        "standard_gates": chipwise_camcheck::gate::standard_gates(&case, &metrics),
        "fidelity_gates": replay.fidelity_gates,
        "collisions": metrics.collisions,
        "gouge_max_mm": metrics.gouge_max_mm,
        "gouge_volume_mm3": metrics.gouge_volume_mm3,
        "reconstructed_entries": entry_origins.len(),
        "missing_entries": missing_entries,
        "rapid_count": rapid_lines.len(),
        "rapid_distance_mm": rapid_distance_mm,
    });
'''


def instrument_pin(text):
    replacements = [
        (RECEIPT_HOOK, RECEIPT_HOOK + "\n" + SAFETY_EVIDENCE),
        (FLOOR_GUARD, SLOT_GUARD),
        ("#[derive(Deserialize)]\nstruct AfterFile {", SLOT_TAG),
    ]
    for old, new in replacements:
        if text.count(old) != 1:
            raise ValueError(f"Expected one replay_after hook in {PIN_MODULE}: {old}")
        text = text.replace(old, new)
    return text


def build_pin(source, scratch):
    tree = scratch / "source"
    module = source / PIN_MODULE
    text = instrument_pin(module.read_text(encoding="utf-8"))
    if scratch.is_relative_to(source):
        raise ValueError("Scratch directory must be outside the pin source tree")
    scratch.mkdir(parents=True)
    ignore = shutil.ignore_patterns(".git", "target")

    def omit_generated_module(directory, names):
        ignored = ignore(directory, names)
        if Path(directory) == module.parent:
            ignored.add(module.name)
        return ignored

    shutil.copytree(source, tree, symlinks=True, ignore=omit_generated_module)
    (tree / PIN_MODULE).write_text(text, encoding="utf-8")
    target = scratch / "target"
    env = {**os.environ, "CARGO_TARGET_DIR": str(target), "CARGO_BUILD_JOBS": "8"}
    command = ["cargo", "test", "--offline", "--locked", "--release", "-j", "8",
               "-p", "chipwise-cam", "--lib", "s5_after_camcheck", "--no-run",
               "--message-format=json"]
    with subprocess.Popen(command, cwd=tree, env=env, text=True, stdout=subprocess.PIPE) as job:
        binary = None
        for line in job.stdout:
            message = json.loads(line)
            if message["reason"] == "compiler-message":
                sys.stderr.write(message["message"].get("rendered") or "")
            if message["reason"] == "compiler-artifact" and message.get("executable"):
                binary = message["executable"]
        if job.wait() or not binary:
            raise ValueError("Could not build the flow receipt executable")
    print(binary)


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def time_seconds(number):
    if type(number) not in (float, int) or not math.isfinite(number) or number < 0:
        raise ValueError(f"Invalid time {number!r} in production receipt")
    return number


def scoped_gaps(plan):
    if plan["passes"]:
        return []
    reasons = ENTRY_GAP_REASONS
    if plan["reachable_remaining_mm2"] == 0:
        reasons = reasons | {"outside_tool_reach"}
    return [
        {"reason": gap["reason"], "area_mm2": gap["area_mm2"]}
        for gap in plan["gaps"]
        if gap["reason"] in reasons
        and 0 < gap["area_mm2"] < math.inf
        and any(len(ring) >= 3 for ring in gap["polylines"])
    ]


def pin_verdict(exit_code, stderr, marker, scope_gaps):
    """Only waive exact, known reference-only messages after the receipt marker."""
    accepted = []
    _, separator, diagnostics = stderr.partition(marker + "\n")
    if exit_code == 0 and separator and not diagnostics.strip():
        return accepted, []
    if exit_code != 101 or not separator or not diagnostics.strip():
        return accepted, [f"Production pin failed before completing its gate report (exit {exit_code})"]

    failures = []
    for line in diagnostics.splitlines():
        endpoint = ENTRY_ENDPOINT.fullmatch(line)
        scope = SCOPE_DIAGNOSTIC.fullmatch(line)
        if ENTRY_BUDGET.fullmatch(line):
            accepted.append(line)
        elif endpoint:
            xyz = json.loads(endpoint[1])
            if len(xyz) == 3 and all(type(value) in (int, float) and math.isfinite(value) for value in xyz):
                accepted.append(line)
            else:
                failures.append(line)
        elif scope and str(int(scope[1])) in scope_gaps:
            accepted.append(line)
        else:
            failures.append(line)
    return accepted, failures


def slot_passes_match(plan, linked):
    slots = [cut for cut in plan["passes"] if cut.get("slot_step")]
    tags = linked.get("slot_pass_tags", [])
    if len(slots) != len(tags):
        return False
    path = linked["after_path"]
    for cut, tag in zip(slots, tags, strict=True):
        first, last = tag["first_chord"], tag["last_chord"]
        if not 0 < first <= last < len(path):
            return False
        if not all(tag[key] == cut["slot_step"][key] for key in ("top_mm", "depth_mm")):
            return False
        positions = path[first - 1:last + 1]
        if len(positions) != len(cut["points"]):
            return False
        for pose, (x, y) in zip(positions, cut["points"], strict=True):
            expected = (x, y, tag["depth_mm"])
            actual = (pose["x"], pose["y"], pose["z_chart_depth"])
            if any(abs(a - b) > 1e-7 for a, b in zip(actual, expected, strict=True)):
                return False
        if any(pose["kind"] != "Cut" for pose in positions[1:]):
            return False
    return True


def evaluate(sample, receipt, raw, after):
    failures = []
    if receipt["sample"] != sample:
        raise ValueError(f"Production replay reported sample {receipt['sample']!r}, expected {sample!r}")
    if receipt["swept_link_certificate_required"] is not True:
        failures.append("Production replay did not require swept link evidence")
    quality = receipt["cutting_quality"]
    for metric in ("engaged_link_moves", "engaged_link_mm", "wrong_direction_moves", "wrong_direction_mm"):
        if quality[metric] != 0:
            failures.append(f"{metric} = {quality[metric]}")
    if receipt["entry_violations"] != 0:
        failures.append(f"{receipt['entry_violations']} unsafe posted entries")
    if receipt["kernel_non_cutting_comparison"]["passed"] is not True:
        failures.append("Posted non-cutting time exceeds the kernel")

    rows = list(zip(receipt["levels"], receipt["level_stock"], receipt["cut_chord_coverage"],
                    receipt["omitted_cut_chords"], receipt["omitted_entry_chords"], strict=True))
    absent_scope_gaps = {}
    levels = []
    for level, (motion, stock, coverage, omitted_cuts, omitted_entries) in enumerate(rows):
        if motion["level"] != level or stock["level"] != level:
            raise ValueError(f"Out-of-order production receipt at level {level}")
        if stock["rapid_collisions"]:
            failures.append(f"L{level} rapid stock contact")
        if omitted_cuts != 0 or omitted_entries != 0:
            failures.append(f"L{level} omitted planned cut or entry motion")
        missing = coverage["reconstructed_cut_moves_without_posted_motion"]
        missing_count = sum(c["last_chord"] - c["first_chord"] + 1 for c in missing)
        nondegenerate_cuts = coverage["exported_cut_chords"] - coverage["zero_length_exported_cut_chords"]
        if missing_count:
            failures.append(f"L{level} exported cut motion missing from posted motion")
        plan = read_json(raw / f"level-{level}-passes.json")
        linked = read_json(after / f"level-{level}-after.json")
        if not slot_passes_match(plan, linked):
            failures.append(f"L{level} linked slot passes differ from the flow plan")
        planned_cuts = sum(
            left != right
            for cut in plan["passes"]
            for left, right in zip(cut["points"], cut["points"][1:])
        )
        if nondegenerate_cuts < planned_cuts:
            failures.append(f"L{level} exported {nondegenerate_cuts} cut chords for {planned_cuts} planned")
        if gaps := scoped_gaps(plan):
            absent_scope_gaps[str(level)] = gaps
        entries = motion["entries"]
        if motion["entry_count"] != len(entries) or len(entries) != len(plan["entries"]):
            failures.append(f"L{level} posted entry count differs from the flow plan")
        for entry in entries:
            if entry["stock_checked"] is not True or entry["stock_collisions"] != 0:
                failures.append(f"L{level} unchecked entry or posted entry stock contact")
        levels.append({
            "level": level, "entry_count": len(entries),
            "entry_s": time_seconds(motion["entry_s"]),
            "rapid_collisions": len(stock["rapid_collisions"]),
            "planned_cut_chords": planned_cuts,
            "exported_cut_chords": nondegenerate_cuts,
            "posted_cut_chords": nondegenerate_cuts - missing_count,
            "omitted_cut_chords": omitted_cuts,
            "omitted_entry_chords": omitted_entries,
        })
    entry_s = time_seconds(receipt["cycle_split"]["entry_s"])
    if not math.isclose(math.fsum(level["entry_s"] for level in levels), entry_s,
                        rel_tol=0, abs_tol=1e-6):
        failures.append("Posted per-level entry times do not match the operation total")

    evidence = receipt.get("flow_safety_evidence")
    if evidence is None:
        failures.append(f"All-motion safety evidence missing. Use the receipt extension in {PIN_MODULE}::replay_after")
    else:
        gates = evidence["standard_gates"] + evidence["fidelity_gates"]
        required = {"validation", "gouge", "collisions", "rapid_through_stock", "l5/tip", "l5/axis", "l5/axis_angle"}
        if missing := required - {gate["name"] for gate in gates}:
            failures.append(f"Missing required production gates {', '.join(sorted(missing))}")
        for gate in gates:
            if gate["pass"] is not True:
                failures.append(f"Production gate {gate['name']} failed with {gate['value']}")
        if evidence["collisions"]:
            failures.append("Posted tool or fixture collision")
        if evidence["missing_entries"]:
            failures.append("Reconstructed flow entry motion missing from posted motion")

    return {
        "sample": sample, "entry_s": entry_s, "levels": levels, "safety_evidence": evidence,
        "entry_violations": receipt["entry_violations"],
        "cutting_quality": quality,
        "non_cutting_comparison": receipt["kernel_non_cutting_comparison"],
        "recorded_entry_gaps": absent_scope_gaps, "failures": failures,
    }


def run_pin(pin, sample, raw, after, output):
    output.mkdir(parents=True)
    receipt_file = output / "after-camcheck.json"
    env = {
        **os.environ,
        "RAYON_NUM_THREADS": "1",
        "S5_SAMPLE": sample,
        "S5_AFTER_DIR": str(after),
        "S5_AFTER_CAMCHECK": str(receipt_file),
        "S5_VERIFY_NC": str(output / "posted.nc"),
        "S5_VERIFY_DECODED_TRACE": str(output / "decoded.tsv"),
    }
    command = [str(pin), PIN_TEST, "--ignored", "--exact", "--nocapture", "--test-threads=1"]
    job = subprocess.run(command, env=env, text=True, capture_output=True)
    (output / "pin.log").write_text(job.stdout + job.stderr, encoding="utf-8")
    if not receipt_file.exists():
        raise ValueError(f"Production pin wrote no receipt (exit {job.returncode}). See {output / 'pin.log'}")

    result = evaluate(sample, read_json(receipt_file), raw, after)
    marker = f"S5 {sample} camcheck wrote {receipt_file}"
    accepted, failures = pin_verdict(job.returncode, job.stderr, marker, result["recorded_entry_gaps"])
    result["pin_exit"] = job.returncode
    result["kernel_entry_and_scope_diagnostics"] = accepted
    result["failures"].extend(failures)
    result["passed"] = not result["failures"]
    with (output / "flow-acceptance.json").open("w", encoding="utf-8") as stream:
        json.dump(result, stream, indent=2, allow_nan=False)
        stream.write("\n")
    for row in result["levels"]:
        print(f"L{row['level']} entry {row['entry_s']:.3f} s ({row['entry_count']} runs)")
    print(f"Total entry {result['entry_s']:.3f} s")
    if evidence := result["safety_evidence"]:
        print(f"Posted rapid {evidence['rapid_count']} commands, {evidence['rapid_distance_mm']:.3f} mm")
    for failure in result["failures"]:
        print(failure, file=sys.stderr)
    print("PASS" if result["passed"] else "FAIL")
    return 0 if result["passed"] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    builder = commands.add_parser("build", help="build the flow replay observer in scratch")
    builder.add_argument("pin_source", type=Path)
    builder.add_argument("scratch", type=Path)
    runner = commands.add_parser("run", help="post and replay linked flow output")
    runner.add_argument("pin", type=Path, help="executable from the build command")
    runner.add_argument("sample")
    runner.add_argument("raw", type=Path, help="flow planner level pass and gap receipts")
    runner.add_argument("after", type=Path, help="S5-linked level paths")
    runner.add_argument("output", type=Path, help="fresh receipt directory")
    args = parser.parse_args()
    try:
        if args.command == "build":
            return build_pin(args.pin_source.resolve(), args.scratch.resolve())
        return run_pin(args.pin.absolute(), args.sample, args.raw.resolve(),
                       args.after.resolve(), args.output.resolve())
    except (OSError, ValueError, KeyError, TypeError) as exc:
        parser.exit(2, f"flow acceptance: {exc}\n")


if __name__ == "__main__":
    sys.exit(main())
