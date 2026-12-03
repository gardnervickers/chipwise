from collections import Counter, defaultdict
from dataclasses import dataclass, field
import gzip
import json
import math
from pathlib import Path
import sys

trace_root = Path(sys.argv[1])
out_dir = Path(sys.argv[2])

@dataclass
class Node:
    parent: int
    kind: str
    label: str
    ns: int = 0
    own_ns: int = 0

class Level:
    def __init__(self, number, selected):
        self.number = number
        self.selected = selected
        self.nodes = {}
        self.plans = []
        self.events = defaultdict(list)
        self.remap = {}
        self.tags = {}
        self.accepted = set()
        self.commits = []
        self.records = []

    def record(self, fields):
        kind, *values = fields
        self.records.append(fields)
        if kind == "start":
            idx, parent, stage, label = values
            idx, parent = int(idx), int(parent)
            self.nodes[idx] = Node(parent, stage, label)
            if stage == "plan":
                self.plans.append(idx)
            self.events[self.plan(idx)].append(("node", idx, stage, label))
        elif kind == "end":
            idx, ns, own_ns = map(int, values)
            self.nodes[idx].ns, self.nodes[idx].own_ns = ns, own_ns
        elif kind == "site":
            idx, site = values
            idx = int(idx)
            self.events[self.plan(idx)].append(("site", idx, site, ""))
        elif kind == "commit":
            parent, origin, first, end, family = values
            origin, first, end = map(int, (origin, first, end))
            plan = self.plan(int(parent))
            self.commits.append((plan, origin, first, end, family))
            if first < end:
                events = self.events[plan]
                self.events[plan] = []
                for tag in range(first, end):
                    self.tags[plan, tag] = (origin, family, events)
        elif kind == "accepted":
            self.accepted.add(int(values[0]))
        elif kind == "remap":
            plan, tag, first, last = map(int, values)
            if plan == self.selected:
                self.remap[first, last] = tag

    def plan(self, idx):
        while idx:
            node = self.nodes[idx]
            if node.kind == "plan":
                return idx
            idx = node.parent
        return 0

    def equivalent_origin(self, origin, events):
        """Match a reused exact prefix to a unique identical candidate sequence."""
        if not origin or any(kind == "node" and idx == origin for kind, idx, _, _ in events):
            return origin
        parent = self.nodes[origin].parent
        if not parent:
            return origin
        candidates = [idx for kind, idx, stage, label in events if kind == "node"
                      and (stage, label) == (self.nodes[parent].kind, self.nodes[parent].label)]
        scopes = defaultdict(list)
        eligible = {parent, *candidates}
        for kind, *fields in self.records:
            if kind == "start" and int(fields[1]) in eligible:
                idx, scope = map(int, fields[:2])
                scopes[scope].append((idx, *fields[2:]))
            elif kind == "site" and int(fields[0]) in eligible:
                scopes[int(fields[0])].append((None, "site", fields[1]))
        original = scopes[parent]
        signature = [item[1:] for item in original]
        matches = [scopes[idx] for idx in candidates
                   if [item[1:] for item in scopes[idx]] == signature]
        if len(matches) != 1:
            return origin
        offset = next(i for i, item in enumerate(original) if item[0] == origin)
        return matches[0][offset][0]

    def ancestors(self, origin):
        origins = [origin]
        all_ids = set()
        while origins:
            idx = origins.pop()
            while idx and idx not in all_ids:
                all_ids.add(idx)
                node = self.nodes[idx]
                if node.kind in {"retessellate", "coalesce"}:
                    origins.append(int(node.label))
                idx = node.parent
        return all_ids

def level_records(path):
    current = None
    for line in path.open():
        if not line.startswith("search22\t"):
            continue
        tag, *fields = line.rstrip("\n").split("\t")[1:]
        if tag == "level":
            if current:
                yield current
            current = Level(*map(int, fields))
        else:
            current.record([tag, *fields])
    if current:
        yield current

def short_label(kind, label):
    if kind == "level":
        return "L+" if label.endswith("finishing") else "L"
    if kind == "front":
        return "Fc" if label.endswith("true") else "Fo"
    if kind == "wall":
        return {"closed=true": "Wc", "closed=false": "Wo"}.get(label, "Ws")
    if kind == "trim":
        side, shape, _ = label.split(",")
        return ("a" if side == "approach" else "e") + shape[0]
    if kind == "pair":
        start, _, end, _ = label.split(",")
        return f"P{start[0]}{end[0]}"
    if kind == "pretrim":
        return "T"
    if kind == "alternate":
        return "A" + label[0]
    if kind == "seam":
        return {"wall tangent": "St", "wall blend": "Sb", "lap": "Sl"}[label.split(",")[0]]
    if kind == "closed-approach":
        return "Ca"
    if kind == "wall-approach":
        return "Wa" + label[0]
    if kind == "wall-ending":
        return "We" + label[0]
    if kind == "closed":
        return "Cn" if label == "next" else "Cf"
    if kind == "chain":
        return "Q"
    if kind == "retessellate":
        return "G"
    if kind == "coalesce":
        return "J"
    if kind == "plan":
        return None
    return None

def rle(tokens):
    result = []
    previous, count = None, 0
    for token in [*tokens, None]:
        if token == previous:
            count += 1
            continue
        if previous:
            result.append(previous if count == 1 else f"{previous}x{count}")
        previous, count = token, 1
    return " ".join(result)

def group(kind, label=""):
    if kind == "trim":
        return "approach trim" if label.startswith("approach,") else "ending trim"
    return {
        "pretrim": "front pretrim",
        "pair": "open approach/ending pair",
        "alternate": "alternate open approach",
        "seam": "lap seam",
        "closed-approach": "lap approach",
        "wall-approach": "wall approach",
        "wall-ending": "wall ending",
        "closed": "closed dispatch",
        "chain": "chain certificate",
        "level": "Poisson level",
        "front": "front contour",
        "wall": "wall run/span",
        "retessellate": "retessellation",
        "coalesce": "wall coalescing",
        "plan": "whole-level attempt",
        "retry": "retry overhead",
        "approach": "approach trim",
        "ending": "ending trim",
    }.get(kind)

channels = [
    "whole-level attempt", "retry overhead", "Poisson level", "front contour",
    "wall run/span", "front pretrim", "approach trim", "ending trim", "open approach/ending pair",
    "alternate open approach", "lap seam", "lap approach", "wall approach",
    "wall ending", "closed dispatch", "retessellation", "wall coalescing", "chain certificate",
]

def percentile(values, fraction):
    if not values:
        return "—"
    return sorted(values)[math.ceil(fraction * len(values)) - 1]

def p50_p95(values):
    return f"{percentile(values, .50)} / {percentile(values, .95)}"

def sample(sample, path):
    per_pass = defaultdict(list)
    wins = defaultdict(list)
    seconds = Counter()
    overall = Counter()
    choices = []
    matching_searches = {}
    total_tags = 0
    with gzip.open(out_dir / f"{sample}-search.tsv.gz", "wt") as raw, \
         (out_dir / f"{sample}-passes.tsv").open("w") as passes:
        print("level\tpass\tfamily\tfirst_chord\tlast_chord\tplan_rank\tcounts\twinner_ranks\tordered_candidates", file=passes)
        for level in level_records(path / "plan.log"):
            print("level", level.number, level.selected, sep="\t", file=raw)
            for record in level.records:
                print(*record, sep="\t", file=raw)
            artifact = json.loads((path / f"level-{level.number}-after.json").read_text())
            tags = artifact["pass_tags"]
            overall["levels"] += 1
            overall["attempts"] += len(level.plans)
            overall["chain"] += sum(n.kind == "chain" for n in level.nodes.values())
            overall["selected_chain"] += sum(n.kind == "chain" and level.plan(i) == level.selected for i, n in level.nodes.items())
            whole_rank = level.plans.index(level.selected) + 1
            for node in level.nodes.values():
                stage = group(node.kind, node.label)
                if stage:
                    seconds[stage] += node.own_ns / 1e9
            for index, tag in enumerate(tags, 1):
                first, last = tag["first_chord"], tag["last_chord"]
                src = level.remap.get((first, last))
                assert src is not None, (sample, level.number, index, first, last)
                if (level.selected, src) not in level.tags:
                    overall["non_chain_tag"] += 1
                origin, _, events = level.tags.get((level.selected, src), (0, "", []))
                equivalent = level.equivalent_origin(origin, events)
                overall["inferred_origin"] += int(equivalent != origin)
                origin = equivalent
                winners = level.ancestors(origin)
                tokens = [f"{'R' if i else 'I'}{i+1}{'*' if id == level.selected else ''}"
                          for i, id in enumerate(level.plans)]
                counts = Counter({"whole-level attempt": len(level.plans),
                                  "retry overhead": len(level.plans) - 1})
                ranks = {"whole-level attempt": whole_rank}
                if whole_rank > 1:
                    ranks["retry overhead"] = whole_rank - 1
                pair = next((idx for idx in winners if level.nodes[idx].kind == "pair"), None)
                selected_trim = set()
                if pair:
                    start, start_trim, ending, end_trim = level.nodes[pair].label.split(",")
                    alternate = next((idx for idx in winners if level.nodes[idx].kind == "alternate"), None)
                    if alternate:
                        start, start_trim = level.nodes[alternate].label.split(",")
                    for side, candidate, trim in (("approach", start, start_trim), ("ending", ending, end_trim)):
                        label = f"{side},{candidate},{trim}"
                        match = next((idx for _, idx, kind, value in events
                                      if kind == "trim" and value == label
                                      and level.nodes[level.nodes[idx].parent].parent == level.nodes[pair].parent), None)
                        if match:
                            selected_trim.add(match)
                local_certified_levels = []
                for event, idx, kind, label in events:
                    if event != "node":
                        code = {
                            "closed.level_45": "X45", "closed.level_25": "X25",
                            "closed.level_10": "X10", "closed.contour": "Xf",
                            "closed.span_approach": "Xa", "closed.departure": "Xe",
                            "wedge.run_lead": "Za", "corner.candidate": "Zc",
                        }.get(kind)
                        if code:
                            tokens.append(code)
                        continue
                    if kind == "closed":
                        local_certified_levels.clear()
                    if kind == "level" and idx in level.accepted:
                        local_certified_levels.append(idx)
                        if idx in winners:
                            matching_searches[level.number, idx] = idx == local_certified_levels[0]
                    code = short_label(kind, label)
                    if code:
                        selected = idx in winners or idx in selected_trim or (
                            kind == "wall-ending" and idx in level.accepted
                            and level.nodes[idx].parent in winners)
                        tokens.append(f"{code}*" if selected else code)
                        stage = group(kind, label)
                        counts[stage] += 1
                        if selected:
                            ranks[stage] = counts[stage]
                for stage in channels:
                    per_pass[stage].append(counts[stage])
                    if stage in ranks:
                        wins[stage].append(ranks[stage])
                if "Poisson level" in ranks:
                    choices.append((ranks["Poisson level"], counts["Poisson level"]))
                overall["unmatched_origin"] += int(origin == 0)
                total_tags += 1
                count_values = " ".join(f"{channels.index(k)+1}={n}" for k, n in counts.items())
                rank_values = " ".join(f"{channels.index(k)+1}={n}" for k, n in ranks.items())
                print(level.number, index, tag["family"], first, last, whole_rank, count_values,
                      rank_values, rle(tokens), sep="\t", file=passes)
    overall["tags"] = total_tags
    rows = {stage: (p50_p95(per_pass[stage]), p50_p95(wins[stage]), len(wins[stage]), seconds[stage]) for stage in channels}
    print(sample, dict(overall), "rate", overall["chain"] / total_tags)
    print(sample, "level winners", Counter(r for r, _ in choices), "evaluated", Counter(n for _, n in choices))
    print(sample, "first passing level matches selected", Counter(matching_searches.values()))
    return rows

results = {name: sample(name, trace_root / name) for name in (sys.argv[3:] or ("bracket", "mold"))}
print("| # | Stage | Bracket count p50 / p95 | Bracket winner p50 / p95 (n) | Bracket s | Mold count p50 / p95 | Mold winner p50 / p95 (n) | Mold s |")
print("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
for i, stage in enumerate(channels, 1):
    cells = []
    for rows in results.values():
        count, rank, n, seconds = rows[stage]
        cells.extend([count, f"{rank} ({n})" if n else "—", f"{seconds:.3f}"])
    print("|", " | ".join([str(i), stage, *cells]), "|")
