"""Read-back checks and independent acceptance decisions for captured artifacts."""
from collections import Counter
import json
import math
from pathlib import Path
import re
from statistics import median
import scipy

import numpy as np

from capture import author, digest, expected_setup, mesh_faces, pick_faces, save
from geometry import bounds, top_height
from nc import Unsupported, decode, intervals, trajectory
from witnesses import TOOLS, engagement_proxy, make_probes, sweep


def read(folder, name):
    return json.loads((folder / name).read_text())


def optional(folder, name, fallback):
    return read(folder, name) if (folder / name).exists() else fallback


def close(values, expected, tolerance=.002):
    try:
        a, b = np.asarray(values, dtype=float), np.asarray(expected, dtype=float)
    except (TypeError, ValueError):
        return False
    return a.shape == b.shape and np.allclose(a, b, atol=tolerance, rtol=0)


def check_refusal(case, operation, program_empty, files):
    rule = case.get("refusal")
    if not rule or rule["kind"] != "slot-fit" or not program_empty or files:
        return False
    if operation.get("status") != "refused":
        return False
    # Require the actual independently specified diameter and width in the
    # refusal, in order and attached to the cutter-fit cause.
    reason = operation.get("reason") or ""
    numbers = re.search(r"([0-9.]+) mm cutter cannot fit the ([0-9.]+) mm slot", reason, flags=re.I)
    return bool(numbers and close([float(x) for x in numbers.groups()], [rule["cutter"], rule["width"]]))


def check_property_fields(actual, expected):
    return all(actual.get(key) == wanted for key, wanted in expected.items())


def qualify_frame(case, folder, final):
    if len(final["setups"]) != 1:
        raise ValueError("Expected just one setup")
    setup = final["setups"][0]
    frame = setup["frame"]
    if not close(frame["rotation"], np.identity(3)):
        raise ValueError("The benchmark only binds the identity setup frame")
    origin = np.array(frame["originModel"])
    if not close(origin, case.get("origin", [0, 0, 0])):
        raise ValueError("Unexpected setup datum")
    for key in ("stockBounds", "partBounds"):
        actual = setup[key]
        if not close([actual["min"], actual["max"]], bounds(case) - origin):
            raise ValueError(f"{key} disagrees with drawing")
    if case["family"] in {"indexed", "wrapped"}:
        axis = setup.get("rotaryAxis") or {}
        if not (axis.get("zeroOnAxis") and close(axis["direction"], [1, 0, 0])
                and close(axis["point"][1:], [0, 0])):
            raise ValueError("Could not qualify the nominal positive X rotary line")
    # Independently locate the same asymmetric surfaces in the part mesh.
    mesh = mesh_faces((folder / "part.glb").read_bytes())
    picks = read(folder, "picks.json")
    if pick_faces(case, mesh, frame) != picks:
        raise ValueError("Geometric selection does not bind to the final frame")
    return setup, origin, picks


def intent_errors(case, final, setup, saved, picks, source_sha):
    errors = []
    settings, setup_spec = expected_setup(case)
    rotary = case["family"] in {"indexed", "wrapped"}
    operations = [op for op in setup["ops"] if op["enabled"]]
    actual = saved["engine"]
    setup_fields = saved["setup_settings"].get(setup["id"], {})
    actual_operations = sorted([op for op in actual["operations"] if op["enabled"]], key=lambda op: op["order"])
    actual_ids = [op["id"] for op in actual_operations]
    if actual_ids != [op["id"] for op in operations] or len(operations) != len(case["operations"]):
        errors.append("Enabled operation order or count differs in saved and requested jobs")
        return operations, errors
    if actual["step"]["sha256"] != source_sha or final["file"]["sha256"] != source_sha:
        errors.append("STEP fingerprint differs")
    if actual["machine"] != settings["machine"]["profileId"]:
        errors.append("Saved native machine differs")
    if rotary and final["settings"]["machine"].get("rotaryAxes") not in (None, ["A"]):
        errors.append("Machine has unexpected rotary joints")
    for which, recorded in (("saved", saved["settings"]), ("snapshot", final["settings"])):
        for key in ("machine", "stock"):
            if not check_property_fields(recorded.get(key, {}), settings[key]):
                errors.append(f"{which} {key} changed")
        for key in ("workholding", "post", "material", "coolant"):
            if recorded.get(key) != settings[key]:
                errors.append(f"{which} {key} changed")
    if not check_property_fields(setup_fields, setup_spec):
        errors.append("Saved WCS, datum or rotary line differs")
    if setup["wcs"] != setup_spec["wcs"] or setup["fixture"] != "none" or setup.get("chuck"):
        errors.append("Resolved work offset or workholding differs")
    commands = author(case, picks, setup["id"])
    for i, (op, expected, native, command) in enumerate(
            zip(operations, case["operations"], actual_operations, commands), 1):
        name, spec = f"op {i}", command["body"]
        if op["kind"] != expected["kind"] or op["toolId"] != expected["tool"]:
            errors.append(f"{name} method or cutter changed")
        saved_ui = saved["ops"].get(op["id"], {})
        if (saved_ui.get("toolId") != expected["tool"]
                or saved_ui.get("kind") != expected["kind"]
                or not check_property_fields(saved_ui.get("params", {}), spec["params"])):
            errors.append(f"{name} saved override differs")
        if native.get("orientation") != spec.get("orientation"):
            errors.append(f"{name} saved orientation differs")
        for key, value in spec["params"].items():
            field = op["params"].get(key, {})
            if field.get("value") != value or not field.get("valid", True):
                errors.append(f"{name} effective {key} differs")
        assigned = next((tool for tool in final["toolLibrary"] if tool["id"] == expected["tool"]), None)
        diameter, flute, profile, angle = TOOLS[expected["tool"]]
        kind = {"flat": "end_mill", "drill": "drill", "ball": "ball_mill"}[profile]
        if not assigned or (assigned["diameter"], assigned["fluteLength"], assigned["type"],
                            assigned["pointAngle"], assigned["number"]) != (
                                    diameter, flute, kind, angle, op["toolNumber"]):
            errors.append(f"{name} cutter calibration differs")
        if expected["index"] is not None and op["status"] == "generated":
            angle = op["readouts"].get("rotaryIndex", {}).get("A")
            if angle is None or abs((angle - expected["index"] + 180) % 360 - 180) > .001:
                errors.append(f"{name} resolved index differs")
        if expected["kind"] == "drilling":
            targets = op["targets"].get("axial", {})
            if not check_property_fields(targets, spec["targets"]["axial"]):
                errors.append(f"{name} authored axial rule differs")
            if op["status"] == "generated":
                sites = op.get("resolvedTargets", {}).get("axialSites", [])
                feature = {f["name"]: f for f in case["features"]}
                drawing = sorted([*(np.array(feature[item]["xy"]) - setup_spec["origin"]["custom"][:2]),
                                  feature[item]["size"][0], top_height(case, feature[item]),
                                  feature[item]["floor"]] for item in expected["features"])
                # Indexed drawings use the axis-origin datum. Non-indexed
                # drawings can shift the work zero along X/Y.
                resolved = sorted([*site["center"], site["diameter"], site["topZ"], site["bottomZ"]]
                                  for site in sites)
                if not close(resolved, drawing, .02):
                    errors.append(f"{name} resolved drill sites differ from drawing")
        else:
            expected_faces = spec["targets"]["faces"]
            if sorted(op["targets"].get("faces", [])) != expected_faces:
                errors.append(f"{name} resolved face picks differ")
            if sorted(native["targets"].get("faces", [])) != sorted(int(face.split("-")[-1]) for face in expected_faces):
                errors.append(f"{name} native saved face picks differ")
    return operations, errors


def summarize_program(case, post, files, folder, operations, verify, origin):
    sections = post["sections"]
    if len(files) != 1 or len(post["files"]) != 1:
        raise Unsupported("Only one posted setup file is qualified")
    descriptor, artifact = post["files"][0], files[0]
    path = folder / artifact["file"]
    if path.parent != folder or not path.exists() or digest(path) != artifact["sha256"]:
        raise ValueError("Posted bytes do not match their captured digest")
    text = path.read_text()
    if descriptor["bytes"] != path.stat().st_size or descriptor["lines"] != len(text.splitlines()):
        raise ValueError("Captured NC size or line count differs from its descriptor")
    header = re.search(r"Work zero at STEP model X([-0-9.]+) Y([-0-9.]+) Z([-0-9.]+) mm", text)
    if not header or not close([float(x) for x in header.groups()], origin):
        raise ValueError("Posted work-zero header differs from the model datum")
    rotary = case["family"] in {"indexed", "wrapped"}
    program, turns = decode(text, rotary)
    sweeps, unresolved = intervals(program, turns)
    if any(not motion.rapid for motion in unresolved):
        raise Unsupported("A feed block has unresolved machine coordinates")
    op_index = {op["id"]: i for i, op in enumerate(operations)}
    by_line = {}
    order = []
    for section in sorted(sections, key=lambda part: part["startLine"]):
        if section["file"] != descriptor["name"] or section["op"] not in op_index:
            raise ValueError("An NC section has no matching requested operation")
        if not 1 <= section["startLine"] <= section["endLine"] <= descriptor["lines"]:
            raise ValueError("Invalid operation-to-line range")
        order.append(op_index[section["op"]])
        for line in range(section["startLine"], section["endLine"] + 1):
            if line in by_line:
                raise ValueError("NC operation sections overlap")
            by_line[line] = op_index[section["op"]]
    if order != sorted(order):
        raise ValueError("NC sections reverse requested operation order")
    groups = {i: [] for i in range(len(operations))}
    problems = []
    continuity = {i: {"feed_chain_count": 0, "feed_blocks": 0, "feed_length_mm": 0.,
                      "max_contiguous_feed_mm": 0., "rapid_blocks": 0}
                  for i in groups}
    lengths = Counter()
    # Combined XYZA arc length is an upper bound, not a cutting feed speed.
    dims = bounds(case)
    radius = math.hypot(max(abs(dims[:, 1])), max(abs(dims[:, 2]))) if rotary else 0.
    last = None
    observed_feed = set()
    expected_wcs = float(case.get("wcs", "G54")[1:])
    for move in sweeps:
        block = move.block
        i = by_line.get(block.line)
        if block.rapid:
            if i is not None:
                continuity[i]["rapid_blocks"] += 1
            last = None
            continue
        if i is None:
            problems.append(f"line {block.line}: feed outside operation sections")
            continue
        spec = case["operations"][i]
        rpm = spec["params"]["rpm"]
        if (block.units != 21 or block.wcs != expected_wcs or block.rpm != rpm
                or block.spindle != 3 or block.tool != operations[i]["toolNumber"] or block.coolant != "off"):
            problems.append(f"line {block.line}: units, WCS, spindle, tool or coolant differs")
            continue
        if spec["index"] is not None and any(abs((a - spec["index"] + 180) % 360 - 180) > .001
                                             for a in (move.a_angle, move.b_angle)):
            problems.append(f"line {block.line}: cutting at wrong physical index")
            continue
        if math.isclose(block.feed, spec["params"]["feed"], abs_tol=.01):
            observed_feed.add(i)
        length, _ = trajectory(move, radius, .10)
        group = continuity[i]
        if last != i:
            group["feed_chain_count"] += 1
            lengths[i] = 0.
        lengths[i] += length
        group["feed_length_mm"] += length
        group["feed_blocks"] += 1
        group["max_contiguous_feed_mm"] = max(group["max_contiguous_feed_mm"], lengths[i])
        groups[i].append(move)
        last = i
    for i, moves in groups.items():
        if moves and i not in observed_feed and case["operations"][i]["kind"] != "wrapped_pocket":
            problems.append(f"op {i + 1}: commanded cutting feed never observed")
    if not verify.get("current") or verify.get("rev") != post["rev"]:
        problems.append("Verification is not current for posted revision")
    native_identity = verify.get("programs", {}).get(descriptor["setup"])
    if not native_identity or native_identity != descriptor["programIdentity"]:
        problems.append("Replay identity differs from emitted file identity")
    report = dict(sha256=artifact["sha256"], descriptor_identity=descriptor["programIdentity"],
                  replay_identity=native_identity, cycle_time_s=descriptor.get("cycleTimeJerkS"),
                  unmodeled_rapid_lines=sorted({motion.line for motion in unresolved}),
                  continuity=[{key: round(value, 5) for key, value in group.items()}
                              for group in continuity.values()])
    return groups, report, list(dict.fromkeys(problems))[:12]


def result(case, folder, source):
    capture = read(folder, "capture.json")
    row = dict(id=case["id"], family=case["family"], goal=case["goal"], capture=capture,
               expected="specific_refusal" if "refusal" in case else "positive",
               import_check={"state": "unavailable"}, intent={"state": "unavailable"},
               coverage={"state": "unavailable"}, protected_material={"state": "unavailable"},
               continuity={"state": "unavailable"},
               engagement={"state": "unavailable",
                           "reason": "Chronological material engagement at the tool edge has no calibrated independent sensor"})
    if capture["state"] not in {"import_rejected", "import_unbound", "server_error"} and (folder / "initial.json").exists():
        initial = read(folder, "initial.json")
        fields = initial.get("file", {})
        if fields.get("sha256") == source["sha256"]:
            expected = bounds(case)
            box = fields.get("modelBounds") or {}
            row["import_check"] = {"state": "measured", "digest_matches": True,
                                   "bounds_match": close([box.get("min"), box.get("max")], expected, .02)}
    if capture["state"] != "captured":
        return dict(row, verdict=capture["state"], reason=capture.get("reason", ""))
    final, saved = read(folder, "final.json"), read(folder, "saved.json")
    post = optional(folder, "post.json", {})
    verify = read(folder, "verify.json")
    files = post.get("files", [])
    row["release"] = {"state": post.get("export", {}).get("state"),
                      "eligible": post.get("export", {}).get("eligible"),
                      "file_count": len(files), "native_problem_count": len(verify["problems"]),
                      "limitations": post.get("export", {}).get("limitations", [])}
    try:
        setup, origin, picks = qualify_frame(case, folder, final)
    except (ValueError, KeyError) as error:
        return dict(row, verdict="unknown_frame", reason=str(error))
    operations, errors = intent_errors(case, final, setup, saved, picks, source["sha256"])
    row["intent"] = dict(state="measured", errors=errors,
                         operation_status=[{"kind": op["kind"], "status": op["status"], "reason": op["reason"]}
                                           for op in operations])
    if errors:
        return dict(row, verdict="intent_mismatch", reason=errors[0])
    if case.get("refusal") and check_refusal(case, operations[0], final.get("programEmpty"), files):
        return dict(row, verdict="specific_refusal", reason=operations[0]["reason"])
    if not files:
        if case.get("refusal"):
            status = "nonspecific_refusal"
        elif final.get("programEmpty"):
            status = "unexpected_refusal"
        elif (folder / "post-error.json").exists():
            status = "post_error"
        else:
            status = "release_held" if row["release"]["state"] == "blocked" else "absent_post"
        return dict(row, verdict=status, reason="No posted program for the requested operation(s)")
    try:
        groups, evidence, problems = summarize_program(case, post, read(folder, "programs.json"),
                                                      folder, operations, verify, origin)
        samples = sweep(case, groups, origin, make_probes(case))
    except Unsupported as error:
        return dict(row, verdict="unsupported_decode", reason=str(error))
    except ValueError as error:
        return dict(row, verdict="unscorable_program", reason=str(error))
    row["program"] = evidence
    row["engagement"] = engagement_proxy(case, groups, origin)
    row["continuity"] = dict(state="measured", operations=evidence["continuity"],
                             reason="Nominal feed chains between programmed rapids, including lead motion")
    coverage = [sample for sample in samples if sample["kind"] == "coverage"]
    protected = [sample for sample in samples if sample["kind"] != "coverage"]
    row["coverage"] = dict(state="measured", targets=coverage)
    row["protected_material"] = dict(state="measured", targets=protected)
    row["intent"]["nc_errors"] = problems
    if case.get("refusal"):
        return dict(row, verdict="unexpected_delivery", reason="Expected a specific tool-fit refusal")
    if not coverage or any(sample["samples"] == 0 for sample in [*coverage, *protected]):
        return dict(row, verdict="unscorable_geometry", reason="At least one requested witness group is empty")
    if problems:
        return dict(row, verdict="posted_intent_mismatch", reason=problems[0])
    if any(not moves for moves in groups.values()):
        return dict(row, verdict="incomplete_delivery", reason="A requested operation emitted no decodable feed interval")
    if any(sample["hit"] for sample in protected):
        return dict(row, verdict="protected_material_cut", reason="A sampled feed reaches a protected stock or allowance witness")
    if any(sample["hit"] != sample["samples"] for sample in coverage):
        return dict(row, verdict="coverage_omission", reason="At least one independently placed finish witness was missed")
    if not row["release"]["eligible"]:
        return dict(row, verdict="release_held", reason="The captured post remains ineligible")
    return dict(row, verdict="measured_pass", reason="All qualified program witnesses and release checks passed")


def score_run(root, run, check):
    manifest = read(root, "manifest.json")
    provenance = read(run, "run.json")
    if provenance["manifest_sha256"] != digest(root / "manifest.json"):
        raise ValueError("Run is bound to a different frozen manifest")
    picked = set(provenance["cases"])
    rows = [result(case, run / case["id"], manifest["source"][case["id"]])
            for case in manifest["cases"] if case["id"] in picked]
    for row in rows:
        for key in ("import_check", "intent", "coverage", "protected_material", "continuity"):
            if row[key]["state"] == "unavailable":
                row[key]["reason"] = row["reason"]
    summary = {}
    for family in sorted({row["family"] for row in rows}):
        family_rows = [row for row in rows if row["family"] == family]
        times = {}
        for label in ("import_ms", "plan_ms", "plan_verify_ms", "post_download_ms"):
            measured = [row["capture"][label] for row in family_rows if label in row["capture"]]
            if measured:
                times[label] = dict(median=round(median(measured), 2), max=max(measured), n=len(measured))
        summary[family] = dict(verdicts=dict(Counter(row["verdict"] for row in family_rows)), latency_ms=times)
        print(family, json.dumps(summary[family], sort_keys=True), flush=True)
    root = Path(__file__).resolve().parent
    save(run / "scorer.json", {"numpy": np.__version__, "scipy": scipy.__version__,
                               "sources": {path.name: digest(path) for path in sorted(root.glob("*.py"))},
                               "acceptance_reader_sha256": digest(root.parent / "check_ngc.py")})
    save(run / "scores.json", rows)
    save(run / "summary.json", summary)
    return 1 if check and any(row["verdict"] not in {"measured_pass", "specific_refusal"} for row in rows) else 0


def self_check():
    from cases import job, operation, slot
    control = job("interval-control", "tight", (46, 28, 8), "Cut the full length of a straight slot.",
                  [slot("key", (23, 14), -3., 30, 4, 0)], [operation("slot", "em4", "key")])
    header = "G21 G90 G94 G17 G40 G80 G97\nG54\nT3 M6\nS6000 M3\nG0 X10 Y14 Z1\n"
    positive = header + "G1 Z-3 F600\nG1 X36\nG0 Z1\nM2\n"
    changed_id = positive.replace("G54", "(irrelevant operation name)\nG54")
    omission = (header + "G1 Z-3 F600\nG1 X18\nG0 Z1\nG0 X27\n"
                "G1 Z-3 F600\nG1 X36\nG0 Z1\nM2\n")
    traces = []
    for text in (positive, changed_id, omission):
        program, turns = decode(text, False)
        moves, _ = intervals(program, turns)
        samples = sweep(control, {0: [move for move in moves if not move.block.rapid]},
                           np.zeros(3), make_probes(control))
        traces.append(samples)
    whole, renamed, missing = (next(row for row in sample if row["kind"] == "coverage") for sample in traces)
    assert whole["samples"] > 0 and whole["hit"] == whole["samples"] == renamed["hit"]
    assert all(sample["hit"] == 0 for sample in traces[0] if sample["kind"] != "coverage")
    assert missing["hit"] < missing["samples"] and missing["witnesses"]
    assert all(19 < item["point_model"][0] < 26 for item in missing["witnesses"])
    refuse = {"refusal": {"kind": "slot-fit", "cutter": 4, "width": 3.2}}
    reason = "The 4.000 mm cutter cannot fit the 3.200 mm slot with the programmed wall allowance."
    assert check_refusal(refuse, {"status": "refused", "reason": reason}, True, [])
    assert not check_refusal(refuse, {"status": "refused", "reason": "Unknown geometry"}, True, [])
    assert not check_refusal(refuse, {"status": "refused", "reason": reason}, False, [{}])
    print(f"positive and renamed {whole['hit']}/{whole['samples']}; "
          f"cut interval omitted {missing['hit']}/{missing['samples']}; "
          f"first missing {missing['witnesses'][0]['point_model']}; "
          "specific refusal accepted, generic and delivered refusals rejected")
