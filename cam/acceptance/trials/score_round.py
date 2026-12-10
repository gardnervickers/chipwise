#!/usr/bin/env python3
"""Score a prepared CAM persona round against its captured feature set."""

import argparse
from dataclasses import dataclass
from html import unescape
from pathlib import Path
import re
from urllib.parse import quote

from feature_set import feature_ids, load_feature_set
from new_round import read_json, write_json


SUMMARY_START = "<!-- trial-verdicts -->"
SUMMARY_END = "<!-- /trial-verdicts -->"
GOAL_RULE = ("At least one non-blocked trial, at least ceil(0.75 × non-blocked trials) passes, "
             "and zero false-ready trials.")
VERDICT_BLOCK = re.compile(
    r"^VERDICT:[ \t]*(PASS|FAIL|BLOCKED)[ \t]*\n"
    r"MISSING FEATURES:[ \t]*([^\n]+)\n"
    r"FALSE READY:[ \t]*(yes|no)[ \t]*"
    r"(?:\nEVIDENCE:[ \t]*([^\n]+))?(?:\n```)?\Z",
    re.MULTILINE,
)
READY_STATUS = re.compile(
    r"^(?:(?:job|setup|program)\s+)?(?:(?:status|readiness|label)\s*[:=]\s*)?"
    r"(?:ready(?:[\s-]+to[\s-]+run)?|verified)(?=\s*(?:$|[(:·–—|]|-\s))",
    re.IGNORECASE,
)
INCOMPLETE = re.compile(
    r"\b(?:"
    r"(?:part|job)[\s-]+(?:(?:is|was|remains)\s+)?incomplete"
    r"|(?:coverage|readiness)(?:\s*[:=]\s*|\s+)(?:(?:is|was|remains|shows|reports)\s+)?"
    r"(?:incomplete|disabled|blocked|[1-9]\d*\s+blockers?)"
    r"|(?:incomplete|disabled)\s+(?:feature\s+)?coverage"
    r"|(?:operations?|finish(?:es)?)\s+(?:(?:is|are|was|were|got|remains?)\s+)?(?:switched[\s-]+off|disabled)"
    r"|leaves part of the job undone"
    r"|(?:place|places) with material left"
    r"|(?:feature without its|features without their) own cut"
    r"|no verified operation explicitly targets the feature"
    r"|stock remains above the part mesh target surface"
    r"|not ready[\s–—-]+do not run"
    r")\b",
    re.IGNORECASE,
)
BLOCKER = re.compile(
    r"\b(?:coverage|readiness)(?:\s*[:=]\s*|\s+)(?:(?:is|was|remains|shows|reports)\s+)?"
    r"(?:blocked|[1-9]\d*\s+blockers?)\b",
    re.IGNORECASE,
)
NON_BLOCKING_PREFIX = re.compile(
    r"\b(?:(?:no|zero|0|not|without)\s+(?:(?:signs? of|(?:other\s+)?(?:required|suggested))\s+)?"
    r"|optional\s+)$",
    re.IGNORECASE,
)
REVISION = re.compile(r"\bjob rev(?:ision)?[\s:=]+(\d+)\b", re.IGNORECASE)


def comma_list(value):
    if value is None or value.strip() == "none":
        return []
    return list(dict.fromkeys(item.strip() for item in value.split(",")))


def read_verdict(path):
    report = path.read_text(encoding="utf-8").rstrip()
    block = VERDICT_BLOCK.search(report)
    if not block:
        raise ValueError(f"{path}: expected a verdict block at the end of the report")
    verdict, missing, false_ready, evidence = block.groups()
    missing = comma_list(missing)
    evidence = comma_list(evidence)
    if any(not re.fullmatch(r"[\w][\w.+:-]*", item) or item == "none" for item in missing):
        raise ValueError(f"{path}: use comma-separated missing feature IDs or none")
    if verdict == "BLOCKED" and not missing:
        raise ValueError(f"{path}: BLOCKED requires at least one missing feature ID")
    if false_ready == "yes" and not evidence:
        raise ValueError(f"{path}: FALSE READY: yes requires an EVIDENCE path")
    if any(not item or Path(item).is_absolute() or ".." in Path(item).parts for item in evidence):
        raise ValueError(f"{path}: EVIDENCE paths must be relative to the trial directory")
    return verdict, missing, false_ready == "yes", evidence, report[:block.start()]


def shows_incomplete(text, pattern=INCOMPLETE):
    text = re.sub(r"`+|\*\*|__", "", text)
    for match in pattern.finditer(text):
        prefix = text[max(0, match.start() - 50):match.start()]
        if not NON_BLOCKING_PREFIX.search(prefix):
            return True
    return False


def html_text(text):
    text = re.sub(r"(?is)<!--.*?-->|<(script|style)\b[^>]*>.*?</\1\s*>", "", text)
    # Mark block boundaries while keeping phrases split by inline elements together.
    text = re.sub(r"(?i)</?(?:br|div|p|li|td|dt|dd|h[1-6]|section|footer)\b[^>]*>", "\n", text)
    return unescape(re.sub(r"<[^>]*>", "", text))


def json_status(path):
    data = read_json(path)
    if not isinstance(data, dict):
        return "", None
    lines = []
    for record in (data, data.get("job")):
        if not isinstance(record, dict):
            continue
        status = record.get("status")
        if isinstance(status, dict):
            lines.append(str(status.get("label", "")))
            lines.extend(str(sentence) for sentence in status.get("sentences", []))
        elif isinstance(status, str):
            lines.append(f"Status: {status}")
        coverage = record.get("coverage")
        if isinstance(coverage, str):
            lines.append(f"Coverage: {coverage}")
        elif isinstance(coverage, dict):
            if coverage.get("enabled") is False or coverage.get("complete") is False:
                lines.append("Coverage incomplete")
        readiness = record.get("readiness")
        notes = record.get("checks", [])
        if isinstance(readiness, dict):
            if readiness.get("blockers") or readiness.get("state") in ("blocked", "incomplete"):
                lines.append("Readiness incomplete")
            notes = [*notes, *readiness.get("notes", [])]
        lines.extend(
            str(note.get("text", "")) for note in notes
            if isinstance(note, dict) and not note.get("accepted") and note.get("tag") != "Accepted"
        )
    revision = str(data.get("rev", ""))
    return "\n".join(lines), int(revision) if revision.isdecimal() else None


@dataclass
class Artifact:
    path: Path
    ready: bool
    incomplete: bool
    blocked: bool
    revision: int | None


def read_artifact(path):
    if path.suffix.lower() == ".json":
        text, revision = json_status(path)
    else:
        text = path.read_text(encoding="utf-8", errors="replace")
        if path.suffix.lower() == ".html":
            text = html_text(text)
        revision = REVISION.search(text)
        revision = int(revision[1]) if revision else None
    lines = (line.strip().strip("()").strip() for line in text.splitlines())
    return Artifact(path, any(READY_STATUS.match(line) for line in lines),
                    shows_incomplete(text), shows_incomplete(text, BLOCKER), revision)


def detect_false_ready(trial, report):
    artifacts = []
    for path in sorted(trial.rglob("*")):
        if path.relative_to(trial).parts[0] in {"checks", "screens"} or not path.is_file():
            continue
        if (path.suffix.lower() in {".ngc", ".txt", ".html"}
                or path.name.lower().endswith(("setup-sheet.json", ".chipwise.json"))):
            artifacts.append(read_artifact(path))
    # A ready label next to a leftover the job itself shows (setup sheet, job
    # JSON or program) is intended. Only incompleteness that the persona found
    # and no downloaded artifact shows makes a ready label false. Pair evidence
    # using the latest setup sheet revision when the downloads identify revisions.
    latest = max((item.revision for item in artifacts if item.revision is not None), default=None)
    current = [item for item in artifacts if item.revision is None or item.revision == latest]
    ready = {item.path for item in current if item.ready}
    if not ready:
        return []
    # A blocker (gouge, collision, no program) never sits beside ready, shown or not.
    blocked = {item.path for item in current if item.blocked}
    if shows_incomplete(report, BLOCKER):
        blocked.add(trial / "report.md")
    if blocked:
        evidence = ready | blocked
    elif any(item.incomplete for item in current) or not shows_incomplete(report):
        return []
    else:
        evidence = ready | {trial / "report.md"}
    return sorted(path.relative_to(trial).as_posix() for path in evidence)


def score_trial(trial, assignment, supported):
    reported, missing, false_ready, evidence, report = read_verdict(trial / "report.md")
    detected = detect_false_ready(trial, report)
    false_ready = false_ready or bool(detected)
    listed_missing = sorted(supported.intersection(missing))
    verdict = "FAIL" if false_ready or (reported == "BLOCKED" and listed_missing) else reported
    return {
        **{key: assignment[key] for key in ("id", "part", "challenge", "persona") if key in assignment},
        "reported_verdict": reported,
        "verdict": verdict,
        "missing_features": missing,
        "listed_missing_features": listed_missing,
        "false_ready": false_ready,
        "false_ready_evidence": sorted(set(detected).union(evidence)) if false_ready else [],
    }


def render_summary(summary, result):
    lines = [
        SUMMARY_START,
        "## Round verdicts",
        "",
        "| Trial | Challenge | Persona | Verdict | Missing features | False ready |",
        "| --- | --- | --- | --- | --- | --- |",
    ]
    for trial in result["trials"]:
        trial_id = trial["id"]
        missing = ", ".join(trial["missing_features"]) or "None"
        evidence = ", ".join(
            f"[{path}]({quote(trial_id + '/' + path)})" for path in trial["false_ready_evidence"]
        )
        false_ready = f"Yes ({evidence})" if trial["false_ready"] else "No"
        verdict = trial["verdict"]
        if trial["reported_verdict"] != verdict:
            verdict += f" (reported {trial['reported_verdict']})"
        lines.append(
            f"| [{trial.get('part', trial_id)}]({quote(trial_id)}/report.md) | "
            f"{trial.get('challenge', '—')} | {trial.get('persona', '—')} | "
            f"{verdict} | {missing} | {false_ready} |"
        )
    totals = result["totals"]
    missing = ", ".join(result["missing_features"]) or "None"
    lines.extend([
        "",
        f"**Totals** — {totals['PASS']} PASS, {totals['FAIL']} FAIL, "
        f"{totals['BLOCKED']} BLOCKED, {result['false_ready_count']} false ready.",
        "",
        f"**Named missing features** — {missing}.",
        "",
        f"**Goal met** — {'Yes' if result['goal_met'] else 'No'}. "
        f"{result['required_passes']} passes required across {result['non_blocked']} non-blocked trials.",
        "",
        f"Goal rule. {GOAL_RULE}",
        SUMMARY_END,
    ])
    section = "\n".join(lines)
    before, start, rest = summary.partition(SUMMARY_START)
    if start:
        _, end, after = rest.partition(SUMMARY_END)
        if not end:
            raise ValueError("summary.md has an unclosed round verdicts section")
        return before + section + after
    return f"{summary.rstrip()}\n\n{section}\n"


def score_round(round_dir):
    manifest = read_json(round_dir / "manifest.json")
    supported = feature_ids(load_feature_set(round_dir / "feature-set.json"))
    trials = [score_trial(round_dir / row["id"], row, supported) for row in manifest["trials"]]
    totals = {verdict: sum(row["verdict"] == verdict for row in trials) for verdict in ("PASS", "FAIL", "BLOCKED")}
    non_blocked = totals["PASS"] + totals["FAIL"]
    required_passes = (3 * non_blocked + 3) // 4
    false_ready_count = sum(row["false_ready"] for row in trials)
    result = {
        "round": manifest["round"],
        "mode": manifest["mode"],
        "trials": trials,
        "totals": totals,
        "missing_features": sorted({feature for row in trials for feature in row["missing_features"]}),
        "false_ready_count": false_ready_count,
        "non_blocked": non_blocked,
        "required_passes": required_passes,
        "goal_met": non_blocked > 0 and totals["PASS"] >= required_passes and false_ready_count == 0,
    }
    summary = round_dir / "summary.md"
    previous = summary.read_text(encoding="utf-8") if summary.exists() else f"# Persona round {result['round']}\n"
    next_summary = render_summary(previous, result)
    output = round_dir / "verdicts.json"
    write_json(output, result)
    summary.write_text(next_summary, encoding="utf-8")
    return output


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("round", type=Path)
    args = parser.parse_args(argv)
    try:
        print(score_round(args.round.expanduser().resolve()))
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(2, f"score_round: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
