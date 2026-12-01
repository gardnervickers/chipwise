#!/usr/bin/env python3
"""Offline acceptance checks for three-axis LinuxCNC trial output."""

import argparse
import json
import math
import re
import sys
from dataclasses import asdict, dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parent
AXES = "XYZ"
PLANES = {17: (0, 1, 2), 18: (2, 0, 1), 19: (1, 2, 0)}
CYCLES = range(81, 90)
RIGID_TAP = 33.1
MOTION_MODES = (0, 1, 2, 3, RIGID_TAP, 80, *CYCLES)
WCS_CODES = (54, 55, 56, 57, 58, 59, 59.1, 59.2, 59.3)
OFFSET_CANCEL_CODES = (92.1, 92.2)
G_GROUPS = (
    MOTION_MODES, (4, 28, 53, *OFFSET_CANCEL_CODES), tuple(PLANES), (20, 21), (90, 91),
    (90.1, 91.1), WCS_CODES, (98, 99), (40,), (43, 49), (61, 61.1, 64), (94,), (97,),
)
M_GROUPS = ((0, 1, 2, 30), (3, 4, 5), (6,), (7,), (8,), (9,))
NUMBER = r"[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)"
WORD = re.compile(rf"([A-Z$])({NUMBER})")
WORDS = set("NGMXYZIJKRLPQFSTH$")
# STEP topology extents in mm (see cam/samples/README.md for overall dimensions).
PARTS = {
    "bracket": ((-60, -40, 0), (60, 40, 25)),
    "manifold": ((-50, -35, 0), (50, 35, 40)),
    "mold": ((-55, -40, 0), (55, 40, 35)),
}
UNKNOWN = (None, None, None)
ABOVE_FIXTURES = math.inf  # Symbolic Z for the commissioned G28 retract position.
EPS = 1e-8
ARC_TOLERANCE = 0.01  # Target chord error in mm.
MAX_EXPANSION = 100_000


@dataclass
class Check:
    id: str
    status: str
    message: str
    lines: list[int]
    severity: str = "normal"


def check(name, status, message, lines=(), severity="normal"):
    return Check(name, status, message, sorted(set(lines)), severity)


@dataclass
class Motion:
    line: int
    code: int | float
    wcs: float
    units: int | None
    tool: int | None
    rpm: float
    spindle: int
    coolant: str
    feed: float
    rapid: bool
    points: tuple
    length: float | None
    machine: str = ""

    def cutting(self, top):
        return (
            not self.rapid
            and self.length != 0
            and any(point[2] is None or point[2] <= top + EPS for point in self.points or (UNKNOWN,))
        )


def split_comments(raw):
    """Separate parenthetical and semicolon comments, retaining tool metadata."""
    code, comments = [], []
    index = 0
    while index < len(raw):
        char = raw[index]
        if char == ";":
            comments.append(raw[index + 1:])
            break
        if char == "(":
            end = raw.find(")", index + 1)
            if end == -1 or "(" in raw[index + 1:end]:
                raise ValueError("unclosed or nested parenthetical comment")
            comments.append(raw[index + 1:end])
            index = end
        elif not char.isspace():
            code.append(char.upper())
        index += 1
    return "".join(code), comments


def parse_block(code):
    words = {}
    gcodes, mcodes = set(), set()
    offset = 0
    while offset < len(code):
        word = WORD.match(code, offset)
        if word is None:
            raise ValueError(f"expected a literal G-code word near {code[offset:offset + 24]!r}")
        letter, literal = word.groups()
        if letter not in WORDS:
            raise ValueError(f"unknown or unsupported word {letter}{literal}")
        value = float(literal)
        if not math.isfinite(value) or abs(value) > 1e12:
            raise ValueError(f"numeric word out of range: {letter}{literal}")
        if letter in "GM":
            codes, groups = (gcodes, G_GROUPS) if letter == "G" else (mcodes, M_GROUPS)
            group = next((group for group in groups if value in group), ())
            if not group:
                raise ValueError(f"unknown or unsupported {letter}{literal}")
            if codes.intersection(group):
                raise ValueError(f"conflicting or repeated modal word {letter}{literal}")
            codes.add(value)
        else:
            if letter in words or (letter == "N" and offset):
                raise ValueError(f"repeated or misplaced word {letter}{literal}")
            words[letter] = value
        offset = word.end()
    return words, gcodes, mcodes


def count(value, word, minimum=1):
    if value < minimum or value != int(value):
        raise ValueError(f"{word} must be an integer >= {minimum}")
    return int(value)


def arc_points(start, end, plane, clockwise, absolute, words, scale, turns):
    u, v, w = plane
    a, b = start[u], start[v]
    x, y = end[u], end[v]
    direction = -1 if clockwise else 1
    if "R" in words:
        radius = abs(words["R"] * scale)
        chord = math.hypot(x - a, y - b)
        if chord <= EPS or chord > 2 * radius + EPS:
            raise ValueError("R arc requires distinct endpoints no more than two radii apart")
        height = math.sqrt(max(0, radius * radius - (chord / 2) ** 2))
        side = direction if words["R"] > 0 else -direction
        cu = (a + x) / 2 - side * (y - b) * height / chord
        cv = (b + y) / 2 + side * (x - a) * height / chord
    else:
        i, j = ("IJK"[axis] for axis in (u, v))
        if absolute:
            cu, cv = words[i] * scale, words[j] * scale
        else:
            cu, cv = a + words.get(i, 0) * scale, b + words.get(j, 0) * scale
        radius = math.hypot(a - cu, b - cv)
    end_radius = math.hypot(x - cu, y - cv)
    mismatch = abs(radius - end_radius)
    tight, loose = (0.005, 0.5) if scale == 1 else (0.0005 * scale, 0.05 * scale)
    if radius <= EPS or mismatch > loose or (mismatch > tight and mismatch > 0.001 * radius):
        raise ValueError("invalid arc centre or start/end radius mismatch")
    first = math.atan2(b - cv, a - cu)
    last = math.atan2(y - cv, x - cu)
    sweep = math.tau if math.hypot(x - a, y - b) <= EPS else ((last - first) * direction) % math.tau
    sweep += (turns - 1) * math.tau
    # At most 5 degrees per chord, with a tighter subdivision on larger arcs.
    step = min(math.radians(5), 4 * math.asin(math.sqrt(min(1, ARC_TOLERANCE / (2 * max(radius, end_radius))))))
    subdivisions = max(1, math.ceil(sweep / step))
    if subdivisions > MAX_EXPANSION:
        raise ValueError("arc exceeds checker sampling limit")
    points = [start]
    for index in range(1, subdivisions):
        t = index / subdivisions
        angle = first + direction * sweep * t
        r = radius + (end_radius - radius) * t
        point = [None, None, None]
        point[u] = cu + r * math.cos(angle)
        point[v] = cv + r * math.sin(angle)
        if start[w] is not None and end[w] is not None:
            point[w] = start[w] + (end[w] - start[w]) * t
        points.append(tuple(point))
    points.append(end)
    axial = None if start[w] is None or end[w] is None else end[w] - start[w]
    length = None if axial is None else math.hypot(sweep * (radius + end_radius) / 2, axial)
    return tuple(points), length


@dataclass
class Program:
    position: tuple = UNKNOWN
    units: int | None = None
    wcs: float = 54
    plane: int = 17
    incremental: bool = False
    absolute_arc: bool = False
    retract: int = 98
    mode: int | float = 0
    selected: int | None = None
    tool: int | None = None
    rpm: float = 0
    spindle: int = 5
    coolant: set = field(default_factory=set)
    feed: float = 0
    cycle: dict = field(default_factory=dict)
    cycle_initial: float | None = None
    motions: list[Motion] = field(default_factory=list)
    errors: list = field(default_factory=list)
    unit_words: list = field(default_factory=list)
    speed_words: list = field(default_factory=list)
    feed_words: list = field(default_factory=list)
    coolant_words: list = field(default_factory=list)
    tool_changes: list = field(default_factory=list)
    pending_g28_retract: int | None = None
    tool_change_retracts: set[int] = field(default_factory=set)
    comments: list = field(default_factory=list)
    dwells: list = field(default_factory=list)
    notes: list = field(default_factory=list)
    end: tuple | None = None

    @property
    def scale(self):
        return 25.4 if self.units == 20 else 1

    def target(self, words):
        return tuple(
            current if axis not in words else (
                current if words[axis] == 0 else
                None if current in (None, ABOVE_FIXTURES) else current + words[axis] * self.scale
            ) if self.incremental else words[axis] * self.scale
            for axis, current in zip(AXES, self.position)
        )

    def record(self, line, code, rapid, points, length, machine="", *, feed=None, spindle=None):
        feed = self.feed if feed is None else feed
        if not rapid and feed <= 0:
            raise ValueError("feed motion requires a positive F")
        coolant = "+".join(f"M{mode}" for mode in sorted(self.coolant)) or "off"
        self.motions.append(Motion(
            line, code, self.wcs, self.units, self.tool, self.rpm,
            self.spindle if spindle is None else spindle,
            coolant, feed, rapid, points, length, machine,
        ))

    def leg(self, line, target, rapid, code):
        if self.position != target or None in target:
            start = self.position
            if None in start or None in target:
                length = None
            elif start[2] == target[2] == ABOVE_FIXTURES:
                length = math.dist(start[:2], target[:2])
            elif ABOVE_FIXTURES in (start[2], target[2]):
                length = None
            else:
                length = math.dist(start, target)
            self.record(line, code, rapid, (self.position, target), length)
        self.position = target

    def machine_move(self, line, axes, code, label):
        if label == "G28" and axes == {"Z"}:
            target = (*self.position[:2], ABOVE_FIXTURES)
            points = (self.position, target)
            message = "Z-only G28 assumes stored Z clears stock and fixtures. Confirm at the controller."
        else:
            target = tuple(None if axis in axes else value for axis, value in zip(AXES, self.position))
            points = ()
            message = (f"{label} machine-coordinate path needs controller positions"
                       if label in ("G28", "G53") else label)
        self.record(line, code, code == 0, points, None, label)
        self.notes.append((line, message))
        self.position = target

    def drill(self, line, words):
        u, v, w = PLANES[self.plane]
        depth_axis = AXES[w]
        repeat = count(words.get("L", 1), "L")
        if repeat > MAX_EXPANSION:
            raise ValueError("canned cycle exceeds checker expansion limit")
        for letter in (depth_axis, "R", "P", "Q"):
            if letter in words:
                self.cycle[letter] = words[letter] * (1 if letter == "P" else self.scale)
        if depth_axis not in self.cycle or "R" not in self.cycle:
            raise ValueError(f"G{self.mode} requires {depth_axis} and R on its first block")
        dwell = self.cycle.get("P", 0)
        if self.mode in (82, 86, 89) and "P" not in self.cycle:
            raise ValueError(f"G{self.mode} requires P dwell")
        peck = self.cycle.get("Q", 0)
        if self.mode == 83 and peck <= 0:
            raise ValueError("G83 requires a positive Q peck depth")
        code = self.mode
        if code in (87, 88):
            self.machine_move(line, AXES, code, f"G{code} unmodeled cycle")
            return
        if code == 84 and (self.spindle != 3 or self.rpm <= 0):
            raise ValueError("G84 requires a clockwise spindle (M3) and positive S")
        if code == 86 and (self.spindle not in (3, 4) or self.rpm <= 0):
            raise ValueError("G86 requires a running spindle and positive S")
        r, depth = self.cycle["R"], self.cycle[depth_axis]
        initial = self.cycle_initial
        if self.incremental:
            if initial in (None, ABOVE_FIXTURES):
                raise ValueError("incremental cycle needs a known initial retract-axis position")
            r += initial
            depth += r
        if depth > r + EPS:
            raise ValueError("canned cycle depth is above its R plane")
        peck_count = (r - depth) / peck if code == 83 else 1
        if peck_count > MAX_EXPANSION // repeat:
            raise ValueError("canned cycle exceeds checker expansion limit")
        pecks = max(1, math.ceil(peck_count))
        if self.feed <= 0:
            raise ValueError("canned cycle requires a positive F")
        clear = max(initial, r) if self.retract == 98 and initial is not None else r
        if self.retract == 98 and initial is None:
            self.notes.append((line, "G98 initial height is unknown; modeled the R-plane retract"))
        if self.position[w] is None or self.position[w] < r:
            self.cycle_leg(line, w, r, True)
        for _ in range(repeat):
            target = self.target({axis: words[axis] for axis in (AXES[u], AXES[v]) if axis in words})
            self.leg(line, target, True, code)
            self.cycle_leg(line, w, r, True)
            for index in range(1, pecks):
                bottom = r - index * peck
                self.cycle_leg(line, w, bottom, False)
                self.cycle_leg(line, w, r, True)
                self.cycle_leg(line, w, min(r, bottom + 0.254), True)
            self.cycle_leg(line, w, depth, False)
            if dwell:
                self.dwells.append((line, dwell))
            if code == 85:
                self.cycle_leg(line, w, r, False)
            self.cycle_leg(line, w, clear, code not in (84, 89))

    def cycle_leg(self, line, axis, coordinate, rapid):
        target = list(self.position)
        target[axis] = coordinate
        self.leg(line, tuple(target), rapid, self.mode)

    def rigid_tap(self, line, words):
        if "Z" not in words or "X" in words or "Y" in words or words.get("K", 0) <= 0:
            raise ValueError("vertical G33.1 requires Z and positive K, with no X/Y")
        if self.spindle != 3 or self.rpm <= 0:
            raise ValueError("G33.1 requires a clockwise spindle (M3) and positive S")
        entry = self.position
        depth = self.target(words)
        if entry[2] in (None, ABOVE_FIXTURES) or depth[2] is None or depth[2] >= entry[2]:
            raise ValueError("G33.1 requires a known entry height above its depth")
        feed = self.rpm * words["K"] * self.scale
        if feed <= 0 or not math.isfinite(feed):
            raise ValueError("G33.1 pitch times speed must be finite and positive")
        length = entry[2] - depth[2]
        self.record(line, RIGID_TAP, False, (entry, depth), length, feed=feed)
        self.record(line, RIGID_TAP, False, (depth, entry), length, feed=feed, spindle=4)
        self.feed_words.append((line, feed))
        self.notes.append((line, "G33.1 reversal overtravel requires controller and setup data"))

    def execute(self, line, words, gs, ms):
        offset_cancel = gs.intersection(OFFSET_CANCEL_CODES)
        if offset_cancel and set(words).intersection(AXES):
            code, = offset_cancel
            raise ValueError(f"the checker requires G{code:g} on a block without axis words")
        if 9 in ms and ms.intersection((7, 8)):
            raise ValueError("M9 conflicts with M7/M8")
        if "$" in words and (words["$"] != 0 or not (ms.intersection((3, 4, 5)) or gs.intersection((84, 86)))):
            raise ValueError("only $0 for spindle commands is supported")
        for letter in "FSPQ":
            if words.get(letter, 0) < 0:
                raise ValueError(f"{letter} must be nonnegative")
        if words.get("N", 0) < 0:
            raise ValueError("N must be nonnegative")
        for letter in "TH":
            if letter in words:
                count(words[letter], letter, 0)

        old_units = self.units
        if "F" in words:
            # LinuxCNC sets F before changing units on the same block.
            self.feed = words["F"] * self.scale
            self.feed_words.append((line, self.feed))
            if old_units is None and 20 in gs:
                self.notes.append((line, "F precedes G20 on this block; assumed startup units are mm"))
        if gs.intersection((20, 21)):
            self.units = int(next(iter(gs.intersection((20, 21)))))
            self.unit_words.append((line, self.units))
        if "S" in words:
            self.rpm = words["S"]
            self.speed_words.append((line, self.rpm))
        if "T" in words:
            self.selected = int(words["T"])
        if 6 in ms:
            if self.selected is None:
                raise ValueError("M6 has no selected tool")
            self.tool = self.selected or None
            self.tool_changes.append((line, self.selected))
            if self.motions and self.motions[-1].line == self.pending_g28_retract:
                self.tool_change_retracts.add(self.motions[-1].line)
            self.pending_g28_retract = None
            self.spindle = 5
        if ms.intersection((3, 4, 5)):
            self.spindle = int(next(iter(ms.intersection((3, 4, 5)))))
        for mode in sorted(ms.intersection((7, 8, 9))):
            self.coolant_words.append((line, int(mode)))
            if mode == 9:
                self.coolant.clear()
            else:
                self.coolant.add(int(mode))
        if gs.intersection(WCS_CODES):
            new_wcs = next(iter(gs.intersection(WCS_CODES)))
            if new_wcs != self.wcs:
                if self.motions:
                    self.notes.append((line, f"work offset changes from G{self.wcs:g} to G{new_wcs:g}"))
                self.position = UNKNOWN
                self.wcs = new_wcs
        if gs.intersection((90, 91)):
            self.incremental = 91 in gs
        if gs.intersection((90.1, 91.1)):
            self.absolute_arc = 90.1 in gs
        if gs.intersection((98, 99)):
            self.retract = 99 if 99 in gs else 98
        plane = int(next(iter(gs.intersection(PLANES)), self.plane))
        explicit = gs.intersection(MOTION_MODES)
        selected_mode = next(iter(explicit), self.mode)
        mode = selected_mode if selected_mode == RIGID_TAP else int(selected_mode)
        _, _, w = PLANES[plane]
        if (mode, plane) != (self.mode, self.plane):
            self.cycle.clear()
        if not self.cycle:
            self.cycle_initial = self.position[w]
        self.mode, self.plane = mode, plane
        axes = set(words).intersection(AXES)
        arc_args = set(words).intersection("IJKR")
        active = bool(axes or (mode in (2, 3) and arc_args)
                      or explicit.intersection((*CYCLES, RIGID_TAP)))
        allowed = set("NGMXYZFST$")
        if 43 in gs:
            allowed.add("H")
        if 64 in gs:
            allowed.update("PQ")
        if 4 in gs:
            if "P" not in words:
                raise ValueError("G4 requires P seconds")
            if 64 in gs or (active and (mode in (2, 3) or mode in CYCLES)):
                raise ValueError("combined G4 and P-using motion or path control is unsupported")
            if words["P"] > 0:
                self.dwells.append((line, words["P"]))
            allowed.add("P")
        if active and 28 not in gs and 53 not in gs:
            if mode in (2, 3):
                allowed.update("IJKRP")
            if mode == RIGID_TAP:
                allowed.add("K")
            if mode in CYCLES:
                allowed.update("RL")
                if mode in (82, 84, 86, 88, 89):
                    allowed.add("P")
                if mode == 83:
                    allowed.add("Q")
                if mode == 87:
                    allowed.update("IJK")
        unused = set(words) - allowed
        if unused:
            raise ValueError(f"unexpected word(s) for this block: {', '.join(sorted(unused))}")

        if 53 in gs:
            if not axes or mode not in (0, 1) or self.incremental:
                raise ValueError("G53 requires G0/G1, absolute distance mode and an XYZ axis")
            self.machine_move(line, axes, mode, "G53")
        elif 28 in gs:
            if explicit and axes:
                raise ValueError("G28 with XYZ cannot share a block with an explicit motion mode")
            if self.incremental and axes == {"Z"} and words["Z"] == 0:
                # The zero increment creates no intermediate travel, even from an unknown pose.
                self.pending_g28_retract = line
            elif axes:
                self.leg(line, self.target(words), True, 0)
            self.machine_move(line, axes or AXES, 0, "G28")
        elif active:
            if mode == 80:
                raise ValueError("axis words with motion canceled by G80")
            if mode in CYCLES:
                self.drill(line, words)
            elif mode == RIGID_TAP:
                self.rigid_tap(line, words)
            elif mode in (2, 3):
                self.arc(line, words)
            else:
                self.leg(line, self.target(words), mode == 0, mode)
        if ms.intersection((0, 1)):
            self.notes.append((line, "M0 program stop" if 0 in ms else "M1 optional stop"))
        if ms.intersection((2, 30)):
            self.end = (line, "M2" if 2 in ms else "M30")

    def arc(self, line, words):
        u, v, _ = PLANES[self.plane]
        centre = {"IJK"[u], "IJK"[v]}
        offsets = set(words).intersection("IJK")
        if "R" in words:
            if offsets or not set(words).intersection((AXES[u], AXES[v])):
                raise ValueError("R arc requires plane endpoint words and no I/J/K")
        elif not offsets or offsets - centre or (self.absolute_arc and offsets != centre):
            raise ValueError("invalid or missing I/J/K for active arc plane/distance mode")
        turns = count(words.get("P", 1), "arc P")
        target = self.target(words)
        if (ABOVE_FIXTURES in (self.position[2], target[2]) or
                any(point[axis] is None for point in (self.position, target) for axis in (u, v))):
            self.notes.append((line, "arc start/end needs numeric coordinates"))
            points, length = (target,), None
        else:
            points, length = arc_points(
                self.position, target, PLANES[self.plane], self.mode == 2,
                self.absolute_arc, words, self.scale, turns,
            )
        self.record(line, self.mode, False, points, length)
        self.position = target


def interpret(source):
    program = Program()
    opening = closing = None
    seen_block = False
    for line, raw in enumerate(source.splitlines(), 1):
        try:
            if program.end and opening is None:
                break
            code, comments = split_comments(raw)
            if program.end and code != "%":
                continue
            words = {}
            if code == "%":
                if opening is not None:
                    closing = line
                    if program.end is None:
                        program.end = (line, "%")
                    break
                if seen_block:
                    raise ValueError("opening % must precede program blocks")
                opening = line
            elif code:
                seen_block = True
                words, gs, ms = parse_block(code)
                program.execute(line, words, gs, ms)
            for comment in comments:
                program.comments.append((line, comment, words.get("T"), program.units))
        except ValueError as error:
            program.errors.append((line, str(error)))
    if opening is not None and closing is None:
        program.errors.append((opening, "opening % has no closing %"))
    return program


@dataclass
class PartSpec:
    overall: tuple
    stock: tuple
    feature_boxes: dict


def spec_point(value, label):
    if not isinstance(value, list) or len(value) != 3 or any(
        type(n) not in (int, float) or not -1e12 <= n <= 1e12 for n in value
    ):
        raise ValueError(f"{label} must have three finite coordinates in mm")
    return tuple(value)


def spec_box(value, label):
    if not isinstance(value, dict):
        raise ValueError(f"{label} must have minimum and maximum coordinate arrays")
    lo = spec_point(value.get("minimum"), f"{label}.minimum")
    hi = spec_point(value.get("maximum"), f"{label}.maximum")
    if any(a >= b for a, b in zip(lo, hi)):
        raise ValueError(f"{label} requires min < max on every axis")
    return lo, hi


def read_part_spec(path):
    spec = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(spec, dict):
        raise ValueError("expected a JSON part spec object")
    overall = spec_point(spec.get("overall_mm"), "overall_mm")
    if any(size <= 0 for size in overall):
        raise ValueError("overall_mm requires positive dimensions on every axis")
    stock = spec_box(spec.get("stock_box_mm"), "stock_box_mm")
    boxes = spec.get("feature_boxes_mm", {})
    if not isinstance(boxes, dict):
        raise ValueError("feature_boxes_mm must be an object of named boxes")
    return PartSpec(overall, stock, {name: spec_box(box, f"feature_boxes_mm.{name}") for name, box in boxes.items()})


def stock_for(part, challenge, part_spec=None):
    if part_spec is None:
        model_lo, model_hi = PARTS[part]
        lo = (*model_lo[:2], model_lo[2] - model_hi[2])
        hi = (*model_hi[:2], 0)
    elif challenge == "oversize-stock":
        x, y, z = part_spec.overall
        lo, hi = (-x / 2, -y / 2, -z), (x / 2, y / 2, 0)
    else:
        lo, hi = part_spec.stock
    side, top = (5, 3) if challenge == "oversize-stock" else (0, 0)
    if challenge == "wcs-g55":
        return ((0, 0, lo[2] - hi[2]), (hi[0] - lo[0], hi[1] - lo[1], 0))
    return ((lo[0] - side, lo[1] - side, lo[2] - top),
            (hi[0] + side, hi[1] + side, hi[2]))


def intersects(start, end, box):
    """Clip a line segment against an axis-aligned box, including its boundary."""
    enter, leave = 0, 1
    for a, b, low, high in zip(start, end, *box):
        delta = b - a
        if abs(delta) <= EPS:
            if not low <= a <= high:
                return False
            continue
        first, last = sorted(((low - a) / delta, (high - a) / delta))
        enter, leave = max(enter, first), min(leave, last)
        if enter > leave:
            return False
    return True


def clearance_contact(start, end, box):
    """Test a straight move with symbolic G28 Z. None means contact is unresolved."""
    low, high = box
    if all(z is not None and z > high[2] for z in (start[2], end[2])):
        return False
    if None in start[:2] or None in end[:2]:
        return None
    if not intersects(start[:2], end[:2], (low[:2], high[:2])):
        return False
    # A vertical move reaches the entire Z interval. A diagonal's height at
    # a given XY point depends on the controller's actual starting height.
    if start[:2] == end[:2] and start[2] is not None and end[2] is not None:
        return True
    return None


def touches(motion, box):
    points = motion.points
    for point in points:
        if all(value is not None and low <= value <= high
               for value, low, high in zip(point, *box)):
            return True
    return any(
        clearance_contact(a, b, box) is True if ABOVE_FIXTURES in (a[2], b[2]) else
        None not in a and None not in b and intersects(a, b, box)
        for a, b in zip(points, points[1:])
    )


def geometry(program, boxes, name, feed_only=()):
    # A stock box describes one work frame. The file does not supply other frames' offsets.
    frame = next((move.wcs for move in program.motions if not move.machine), None)
    moves = [move for move in program.motions if (not move.machine or move.points) and move.wcs == frame]
    unknown = [move.line for move in program.motions if (move.machine and not move.points) or move.wcs != frame]
    known_position = False
    for move in moves:
        if len(move.points) == 2 and any(point[2] == ABOVE_FIXTURES for point in move.points):
            start, end = move.points
            # The controller review covers the initial machine retract from an unknown pose.
            initial_retract = move.machine and not known_position and start[2] is None
            checked_boxes = boxes if move.rapid else [*boxes, *feed_only]
            if not initial_retract and any(clearance_contact(start, end, box) is None
                                           for _, box in checked_boxes):
                unknown.append(move.line)
        elif move.length is None and (known_position or not move.rapid):
            unknown.append(move.line)
        elif move.length is None and len(move.points) == 2:
            start, end = move.points
            # The initial XY position is unknown. A lateral move at an
            # established height still needs review if it could cross a box.
            if None not in end and start[2] == end[2] and any(
                all(a is None or (min(a, b) <= high and max(a, b) >= low)
                    for a, b, low, high in zip(start, end, *box))
                for _, box in boxes
            ):
                unknown.append(move.line)
        if move.points and None not in move.points[-1]:
            known_position = True
    unknown.extend(line for line, note in program.notes if note.startswith("G98 initial height"))
    hits = [
        (label, move.line)
        for label, box in boxes
        for move in moves
        if touches(move, box)
    ]
    hits.extend(
        (label, move.line)
        for label, box in feed_only
        for move in moves
        if not move.rapid and touches(move, box)
    )
    if hits:
        labels = ", ".join(sorted({label for label, _ in hits}))
        return check(name, "FAIL", f"Programmed tool-tip path intersects {labels}.", (line for _, line in hits))
    if unknown or not moves or not known_position:
        return check(name, "MANUAL", "Check unresolved motion against the fixture in the controller's coordinates.", unknown)
    return check(name, "PASS", f"Modeled G{frame:g} tool-tip paths clear the configured boxes.",
                 (move.line for move in moves))


def stock_top_center(stock):
    lo, hi = stock
    return (lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, hi[2]


def exclude_region(program, part, stock, cuts, part_spec=None):
    x, y, z = stock_top_center(stock)
    if part_spec is None:
        model_lo, model_hi = PARTS[part]
        x += model_lo[0]
        y += model_lo[1]
        bottom = z - (model_hi[2] - model_lo[2])
        box = ((x, y, bottom), (x + 20, y + 20, z))
    else:
        dx, dy, dz = stock_top_center(part_spec.stock)
        box = tuple((a + x - dx, b + y - dy, c + z - dz)
                    for a, b, c in part_spec.feature_boxes["exclude-region"])
    return geometry(program, [("the 20 × 20 mm datum keep-out", box)], "exclude-region")


def clamps(program, part, stock, cuts):
    lo, hi = stock
    x, z = 0, hi[2]
    boxes = [
        (f"the {side}Y clamp", ((x - 12.5, y - 7.5, z), (x + 12.5, y + 7.5, z + 20)))
        for side, y in (("-", lo[1]), ("+", hi[1]))
    ]
    return geometry(program, boxes, "clamps")


def vise(program, part, stock, cuts):
    lo, hi = stock
    x, grip = (lo[0] + hi[0]) / 2, lo[2] + 6
    inf = math.inf
    if grip > hi[2]:
        return check("vise-low-grip", "FAIL", "Stock is thinner than the 6 mm grip.")
    jaws = [
        ("the -Y jaw", ((x - 75, -inf, lo[2]), (x + 75, lo[1], grip))),
        ("the +Y jaw", ((x - 75, hi[1], lo[2]), (x + 75, inf, grip))),
    ]
    below = grip - EPS
    sides = [("the side-cut depth limit", box) for box in (
        ((-inf, -inf, -inf), (lo[0], inf, below)),
        ((hi[0], -inf, -inf), (inf, inf, below)),
        ((-inf, -inf, -inf), (inf, lo[1], below)),
        ((-inf, hi[1], -inf), (inf, inf, below)),
    )]
    return geometry(program, jaws, "vise-low-grip", sides)


@dataclass
class Tool:
    diameter: float | None
    kind: str | None
    flutes: int | None
    angle: float | None
    source: str


def describe_tool(comment, scale, source, diameter=None):
    if diameter is None:
        match = re.search(rf"(?:\bD(?:IA(?:METER)?)?\s*=?\s*|[Ø⌀]\s*)({NUMBER})(?:\s*(mm|in|inch|\x22))?", comment, re.I)
        if match is None:
            match = re.search(rf"(?<![\w.])({NUMBER})\s*(mm\b|in(?:ch)?\b|\x22)", comment, re.I)
        if match:
            unit = (match[2] or "").lower()
            diameter = float(match[1]) * (1 if unit == "mm" else 25.4 if unit else scale)
    kind = next((kind for kind, pattern in (
        ("chamfer", r"\bchamfer(?:ing)?\b"),
        ("spot", r"\bspot(?:ting)?[ -]*drill\b"),
        ("ball", r"\bball(?:[ -]*nose|[ -]*end(?:[ -]*mill)?)?\b"),
        ("flat", r"\bflat\b|\bsquare[ -]*end"),
        ("drill", r"\bdrill\b"),
        ("other", r"\b(?:bull[ -]*nose|face[ -]*mill|tap|reamer|thread[ -]*mill)\b"),
    ) if re.search(pattern, comment, re.I)), None)
    flutes = re.search(r"(\d+)\s*-?\s*(?:flutes?|fl)\b", comment, re.I)
    degrees = r"\s*(?:°|deg(?:rees?)?\b)"
    taper = re.search(rf"\bTAPER\s*=\s*({NUMBER}){degrees}", comment, re.I)
    description = comment if taper is None else comment[:taper.start()] + " " + comment[taper.end():]
    angle = re.search(rf"({NUMBER}){degrees}", description, re.I)
    included = float(angle[1]) if angle else None
    if included is None and taper and kind in ("chamfer", "spot"):
        included = 2 * float(taper[1])
    return Tool(diameter, kind, int(flutes[1]) if flutes else None, included, source)


def tool_metadata(program, table):
    result = {}
    for line, comment, selected, units in program.comments:
        match = re.match(r"\s*(?:tool\s*#?\s*|T\s*)(\d+)\b", comment, re.I)
        number = int(match[1]) if match else int(selected) if selected is not None else None
        if number is not None:
            # Header tool lists commonly appear before the units preamble.
            declared = units or (program.unit_words[0][1] if program.unit_words else 21)
            description = comment[match.end():] if match else comment
            tool = describe_tool(description, 25.4 if declared == 20 else 1, f"NGC line {line}")
            result.setdefault(number, []).append(tool)
    if table:
        for line, row in enumerate(table.read_text(encoding="utf-8-sig").splitlines(), 1):
            fields, _, comment = row.partition(";")
            number = re.search(r"(?:^|\s)T\s*(\d+)\b", fields, re.I)
            diameter = re.search(rf"(?:^|\s)D\s*({NUMBER})", fields, re.I)
            if number:
                tool = describe_tool(comment, 1, f"{table.name} line {line}", float(diameter[1]) if diameter else None)
                result.setdefault(int(number[1]), []).append(tool)
    return result


CAROUSEL = (
    Tool(10, "flat", 3, None, ""), Tool(6, "flat", 2, None, ""),
    Tool(3, "ball", None, None, ""), Tool(5, "drill", None, None, ""),
    Tool(None, "spot", None, 90, ""),
)
TOOL_FIELDS = ("diameter", "kind", "flutes", "angle")


def tool_fields(records):
    values = {}
    conflicts = []
    for key in TOOL_FIELDS:
        observed = [getattr(record, key) for record in records if getattr(record, key) is not None]
        if observed:
            values[key] = observed[0]
            if any(not matches_tool_field(key, observed[0], other) for other in observed[1:]):
                conflicts.append(key)
    return values, conflicts


def matches_tool_field(key, expected, observed):
    if key == "diameter":
        return abs(expected - observed) <= 0.05
    if key == "angle":
        return abs(expected - observed) <= 0.1
    return expected == observed


def carousel_rule(program, part, stock, cuts, metadata):
    used = {number for _, number in program.tool_changes if number} | {move.tool for move in cuts}
    failed, manual, confirmed = [], [], []
    for number in sorted(used, key=lambda number: (number is None, number)):
        if number is None:
            manual.append(("cut with no recorded loaded tool", [move.line for move in cuts if move.tool is None]))
            continue
        lines = [line for line, tool in program.tool_changes if tool == number]
        records = metadata.get(number, [])
        fields, conflicts = tool_fields(records)
        candidates = [
            {key for key in TOOL_FIELDS if getattr(allowed, key) is not None and key not in fields}
            for allowed in CAROUSEL
            if all(getattr(allowed, key) is None or matches_tool_field(key, getattr(allowed, key), observed)
                   for key, observed in fields.items())
        ]
        evidence = ", ".join(record.source for record in records)
        label = f"T{number}" + (f" ({evidence})" if evidence else "")
        if conflicts:
            manual.append((f"{label} has conflicting {', '.join(conflicts)}", lines))
        elif not candidates:
            failed.append((f"{label} does not match the allowed carousel", lines))
        elif any(not missing for missing in candidates):
            confirmed.append((label, lines))
        else:
            manual.append((f"{label} needs tool type, size, flute count or angle confirmation", lines))
    outcomes = failed + manual + confirmed
    status = "FAIL" if failed else "MANUAL" if manual or not used else "PASS"
    return check("tool-limit", status, ". ".join(label for label, _ in outcomes) or "No tool change or cut identified.",
                 (line for _, lines in outcomes for line in lines))


def chamfer_rule(program, part, stock, cuts, metadata):
    tools = {move.tool for move in cuts}
    for number in sorted(tools - {None}):
        records = metadata.get(number, [])
        fields, conflicts = tool_fields(records)
        if not conflicts and fields.get("kind") == "chamfer" and matches_tool_field("angle", 90, fields.get("angle", 0)):
            evidence = ", ".join(record.source for record in records if record.kind or record.angle)
            return check("chamfers", "PASS", f"T{number} is identified as a 90° chamfer mill ({evidence}). "
                         "Review 0.5 mm × 45° geometry and edge coverage in simulation.",
                         (move.line for move in cuts if move.tool == number))
    unresolved = any(
        number is None or not fields.get("kind") or conflicts
        or (fields["kind"] == "chamfer" and "angle" not in fields)
        for number in tools
        for fields, conflicts in (tool_fields(metadata.get(number, [])),)
    )
    return check("chamfers", "MANUAL" if unresolved else "FAIL",
                 "Confirm the 90° chamfer tool and review 0.5 mm × 45° geometry on all top outer and hole edges."
                 if unresolved else "No feed cut uses an identified 90° chamfer mill.",
                 (move.line for move in cuts))


def profile_runs(program):
    run = []
    for move in program.motions:
        points = move.points
        if move.rapid or move.code in CYCLES or move.length is None or move.machine:
            if run:
                yield run
                run = []
            continue
        if run and (run[-1][0].wcs != move.wcs or run[-1][0].tool != move.tool or run[-1][2] != points[0]):
            yield run
            run = []
        run.extend((move, a, b) for a, b in zip(points, points[1:]))
    if run:
        yield run


def tab_rule(program, part, stock, cuts):
    best = []
    for run in profile_runs(program):
        base = min(min(a[2], b[2]) for _, a, b in run)
        if base > stock[0][2] + 0.25:
            continue
        # Reject local pocket/linking moves. Finishing the full profile spans most of the stock.
        points = [run[0][1]] + [end for _, _, end in run]
        if any(max(p[axis] for p in points) - min(p[axis] for p in points) <
               0.75 * (stock[1][axis] - stock[0][axis]) for axis in (0, 1)):
            continue
        # Each excursion must begin and end at profile depth and move laterally at the raised level.
        tabs, raised, bracketed = [], [], False
        for move, a, b in run:
            if abs(a[2] - base) <= 0.05:
                bracketed, raised = True, []
            if abs(a[2] - base - 1) <= 0.15 and abs(b[2] - base - 1) <= 0.15:
                raised.append((move.line, math.dist(a[:2], b[:2])))
            if abs(b[2] - base) <= 0.05:
                if bracketed and 2.5 <= sum(length for _, length in raised) <= 3.5:
                    tabs.append(sorted({line for line, length in raised if length > EPS}))
                bracketed, raised = True, []
        if len(tabs) > len(best):
            best = tabs
    if len(best) == 4:
        return check("tabs", "PASS", "One final-depth run has four raised plateaus near 3 mm wide and 1 mm high. "
                     "Confirm they are holding tabs on the outside profile in simulation.",
                     (line for tab in best for line in tab))
    return check("tabs", "MANUAL", f"Found {len(best)} matching raised plateaus in the best feed run. "
                 "Inspect the outside contour for exactly four 3 × 1 mm holding tabs, including ramped tabs.",
                 (line for tab in best for line in tab))


def air_rule(program, part, stock, cuts):
    mist = [line for line, mode in program.coolant_words if mode == 7]
    flood = [line for line, mode in program.coolant_words if mode == 8]
    if flood or not mist:
        return check("no-coolant", "FAIL", "Expected an M7 command and no M8 flood commands.", flood or mist)
    return check("no-coolant", "PASS", "M7 is present and M8 is absent. Confirm the machine maps M7 to air and "
                 "the cutting data suits air blast.", mist)


def titanium_rule(program, part, stock, cuts):
    missing = [move.line for move in cuts if "M8" not in move.coolant]
    if missing or not cuts:
        return check("material-ti", "FAIL", "Expected M8 flood coolant during titanium cuts.", missing)
    return check("material-ti", "MANUAL", "M8 is active during cuts. Review Ti-6Al-4V surface speed, "
                 "chipload consistency and minimum tool stickout.", (move.line for move in cuts))


def delrin_rule(program, part, stock, cuts):
    if program.dwells:
        return check("material-delrin", "FAIL", "Positive program or cycle dwell found.",
                     (line for line, _ in program.dwells))
    return check("material-delrin", "MANUAL", "No positive dwell found. Review Delrin cutting data for rubbing "
                 "and verify one full-depth finishing pass with no spring pass.")


def rpm_rule(program, part, stock, cuts):
    speeds = [(line, rpm) for line, rpm in program.speed_words if rpm > 0]
    violations = [(line, rpm) for line, rpm in speeds if not 6000 <= rpm <= 24000]
    violations.extend((move.line, move.rpm) for move in cuts if not 6000 <= move.rpm <= 24000)
    if violations:
        values = ", ".join(f"{rpm:g}" for rpm in sorted({rpm for _, rpm in violations}))
        return check("low-hp", "FAIL", f"RPM outside the 6000–24000 range: {values}.",
                     (line for line, _ in violations))
    return check("low-hp", "PASS" if speeds else "MANUAL",
                 "Positive S commands are within 6000–24000 rpm. Verify ≤0.8 kW cutting power separately."
                 if speeds else "No positive S command found. Verify RPM and ≤0.8 kW cutting power.",
                 (line for line, _ in speeds))


def wcs_rule(program, part, stock, cuts):
    moves = [move for move in program.motions if move.line not in program.tool_change_retracts]
    wrong = [move.line for move in moves if move.wcs != 55 or move.machine in ("G28", "G53")]
    if wrong:
        return check("wcs-g55", "FAIL", "Motion uses a work offset other than G55 or bypasses it through G28/G53.", wrong)
    if not moves:
        return check("wcs-g55", "FAIL", "No G55 motion found.")
    return check("wcs-g55", "PASS", "Work moves use G55. Verify the actual G55 origin is stock min X, min Y, top Z.",
                 (move.line for move in moves))


def inch_rule(program, part, stock, cuts):
    wrong = [move.line for move in program.motions if move.units != 20]
    inch = [line for line, units in program.unit_words if units == 20]
    return check("inch-output", "FAIL" if wrong or not inch else "PASS",
                 "Expected G20 inch units for all motion." if wrong or not inch else "G20 inch units active for all motion.",
                 wrong or inch)


# Rules are keyed by the IDs in challenges.json. String entries require human review.
RULES = {
    "material-ti": titanium_rule,
    "material-delrin": delrin_rule,
    "finish-ra": "Review a dedicated climb finish pass, 0.2 mm roughing allowance, fine stepover and actual Ra 0.8 µm.",
    "finish-pattern": "Isolate finishing on the large top face and verify the cut passes are parallel to X and one-way.",
    "chamfers": chamfer_rule,
    "exclude-region": exclude_region,
    "clamps": clamps,
    "vise-low-grip": vise,
    "tool-limit": carousel_rule,
    "low-hp": rpm_rule,
    "oversize-stock": "Simulate a blank with 5 mm per XY side and 3 mm on top. Verify facing and the outside profile leave no excess.",
    "tabs": tab_rule,
    "no-coolant": air_rule,
    "adaptive": "Review every pocket's roughing strategy and simulate radial engagement with the real stock and tool. Verify ≤10%.",
    "wcs-g55": wcs_rule,
    "inch-output": inch_rule,
}


def verdict(checks):
    return next((status for status in ("FAIL", "MANUAL") if status in checks), "PASS")


def maximum(name, words, unit):
    value = max((value for _, value in words), default=0)
    return check(name, "PASS", f"Maximum commanded {unit}: {value:g}." if words else f"No {name[-1].upper()} word.",
                 (line for line, observed in words if observed == value)), value


def review_program(program, part, challenge, stock, table, part_spec=None):
    moves = program.motions
    top = stock[1][2]
    cuts = [move for move in moves if move.cutting(top)]
    missing_units = [move.line for move in moves if move.units is None]
    spindle_off = [move.line for move in cuts if move.spindle not in (3, 4) or move.rpm <= 0]
    coolant_modes = sorted({move.coolant for move in cuts})
    lo, hi = stock
    below_top = ((lo[0], lo[1], -math.inf), (hi[0], hi[1], top - EPS))
    low_rapids = [move.line for move in moves if move.rapid and touches(move, below_top)]
    machine = [move for move in moves if move.machine in ("G28", "G53")]
    unmodeled = [move for move in moves if move.machine and move.machine not in ("G28", "G53")]
    used_tools = sorted({number for _, number in program.tool_changes if number})
    feed_moves = [move for move in moves if not move.rapid]
    duration = 0.0
    unknown_time = []
    for move in feed_moves:
        seconds = None if move.length is None else move.length / move.feed * 60
        if seconds is None or not math.isfinite(duration + seconds):
            unknown_time.append(move.line)
        else:
            duration += seconds

    units = sorted({units for _, units in program.unit_words})
    unit_evidence = ", ".join("G20 (inch)" if value == 20 else "G21 (mm)" for value in units)
    checks = [
        check("parse", "FAIL" if program.errors else "PASS",
              " ".join(f"Line {line}: {error}." for line, error in program.errors) or "All executed blocks parsed.",
              (line for line, _ in program.errors)),
        check("units", "FAIL" if not units or missing_units else "PASS",
              "Set G20/G21 before the first motion." if not units or missing_units else f"Explicit units: {unit_evidence}.",
              missing_units or (line for line, _ in program.unit_words)),
        check("program-end", "PASS" if program.end else "FAIL",
              f"Ends with {program.end[1]}." if program.end else "Missing M2, M30 or paired % delimiters.",
              [program.end[0]] if program.end else []),
        check("motion", "PASS" if moves else "FAIL",
              "Program contains motion." if moves else "No executable motion found.",
              (move.line for move in moves)),
        check("spindle", "FAIL" if spindle_off else "PASS",
              "Feed cut without M3/M4 and a positive S." if spindle_off else
              "Spindle was commanded on for feed cuts." if cuts else "No feed cuts at or below stock top.",
              spindle_off or (move.line for move in cuts)),
        check("coolant", "PASS", f"Coolant during feed cuts: {', '.join(coolant_modes) or 'no feed cuts'}. "
              f"Commands: {', '.join('M' + str(mode) for mode in sorted({mode for _, mode in program.coolant_words})) or 'none'}.",
              [line for line, _ in program.coolant_words] + [move.line for move in cuts]),
        check("rapid-clearance", "PASS",
              f"Rapid below stock top (Z={top:g} mm) inside stock XY. Review clearance and any drilling retracts."
              if low_rapids else "No modeled rapid below stock top inside stock XY.",
              low_rapids, "warning" if low_rapids else "normal"),
        check("machine-moves", "MANUAL" if unmodeled else "PASS",
              "G87/G88 travel requires manual review." if unmodeled else
              "G28/G53 machine legs recorded for controller verification." if machine else "No G28/G53 machine legs.",
              (move.line for move in machine + unmodeled)),
        check("tools", "PASS", f"Loaded tools: {', '.join(f'T{tool}' for tool in used_tools) or 'none recorded'}.",
              (line for line, _ in program.tool_changes)),
        check("estimated-cut-time", "PASS",
              f"{duration:.2f} s at programmed feed rates." +
              (" Partial estimate. Feed geometry is unresolved on the cited lines." if unknown_time else ""),
              unknown_time or (move.line for move in feed_moves), "warning" if unknown_time else "normal"),
    ]
    max_s, rpm = maximum("max-s", program.speed_words, "RPM")
    max_f, feed = maximum("max-f", program.feed_words, "feed (mm/min)")
    checks.extend((max_s, max_f))
    rule = RULES.get(challenge, "Review this challenge in CAM and the controller preview.")
    if isinstance(rule, str):
        checks.append(check(challenge, "MANUAL", rule))
    elif rule in (carousel_rule, chamfer_rule):
        checks.append(rule(program, part, stock, cuts, tool_metadata(program, table)))
    elif rule is exclude_region:
        checks.append(rule(program, part, stock, cuts, part_spec))
    else:
        checks.append(rule(program, part, stock, cuts))
    stats = {
        "max_spindle_rpm": rpm,
        "max_feed_mm_min": feed,
        "tools": used_tools,
        "estimated_cut_seconds": duration,
        "coolant_modes": coolant_modes,
    }
    return checks, stats


def stock_arg(value):
    try:
        values = tuple(float(item) for item in value.split(","))
        if len(values) != 6 or any(not math.isfinite(n) or abs(n) > 1e12 for n in values):
            raise ValueError
        lo, hi = values[:3], values[3:]
        if any(a >= b for a, b in zip(lo, hi)):
            raise ValueError
    except ValueError:
        raise argparse.ArgumentTypeError("expected x0,y0,z0,x1,y1,z1 in mm with min < max on every axis") from None
    return lo, hi


class AcceptanceArguments(argparse.ArgumentParser):
    def error(self, message):
        self.print_usage(sys.stderr)
        self.exit(1, f"{self.prog}: error: {message}\n")


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    # argparse otherwise classifies a comma-separated negative coordinate as an option.
    for index in range(len(argv) - 2, -1, -1):
        if argv[index] == "--stock" and argv[index + 1].startswith("-") and "," in argv[index + 1]:
            argv[index:index + 2] = ["--stock=" + argv[index + 1]]
    catalog = {entry["id"]: entry["text"] for entry in json.loads((HERE / "challenges.json").read_text(encoding="utf-8"))}
    catalog.setdefault("inch-output", "Use G20 inch units for all output motion.")
    categories = sorted(catalog)
    parser = AcceptanceArguments(description=__doc__)
    parser.add_argument("files", type=Path, nargs="+", metavar="file.ngc")
    parser.add_argument("--challenge", required=True, choices=categories)
    parser.add_argument("--part", required=True, choices=(*PARTS, "challenge"))
    parser.add_argument("--part-spec", type=Path, metavar="file.json", help="generated challenge part spec")
    parser.add_argument("--stock", type=stock_arg, metavar="x0,y0,z0,x1,y1,z1")
    parser.add_argument("--tool-table", type=Path, help="LinuxCNC tool table in mm (default: tool.tbl beside each NGC file)")
    parser.add_argument("--json", action="store_true", help="emit a JSON report")
    args = parser.parse_args(argv)

    part_spec = None
    if args.part == "challenge":
        if args.part_spec is None:
            parser.error("--part challenge requires --part-spec")
        try:
            part_spec = read_part_spec(args.part_spec)
        except (OSError, ValueError) as error:
            parser.error(f"invalid part spec {args.part_spec}: {error}")
        if args.challenge == "exclude-region" and "exclude-region" not in part_spec.feature_boxes:
            parser.error(f"part spec {args.part_spec} requires feature_boxes_mm.exclude-region for this challenge")
    elif args.part_spec is not None:
        parser.error("--part-spec requires --part challenge")

    results = []
    stock = args.stock or stock_for(args.part, args.challenge, part_spec)
    for path in args.files:
        notes = []
        try:
            program = interpret(path.read_text(encoding="utf-8-sig"))
            sibling = path.with_name("tool.tbl")
            table = args.tool_table or (sibling if sibling.is_file() else None)
            checks, stats = review_program(program, args.part, args.challenge, stock, table, part_spec)
            notes = [{"line": line, "message": message} for line, message in program.notes]
        except (OSError, UnicodeError) as error:
            checks, stats = [check("input", "FAIL", str(error))], {}
        results.append({
            "file": str(path), "part": args.part, "challenge": args.challenge,
            "challenge_text": catalog[args.challenge], "stock_mm": stock,
            "verdict": verdict({item.status for item in checks}),
            "checks": [asdict(item) for item in checks], "stats": stats, "notes": notes,
        })
    overall = verdict({result["verdict"] for result in results})
    if args.json:
        print(json.dumps({"verdict": overall, "results": results}, ensure_ascii=False, indent=2, allow_nan=False))
    else:
        for result in results:
            print(f"{result['file']} — {result['verdict']} ({args.part}, {args.challenge})")
            for item in result["checks"]:
                lines = item["lines"]
                shown = ", ".join(map(str, lines[:12]))
                suffix = f" (lines {shown}{f', +{len(lines) - 12} more' if len(lines) > 12 else ''})" if lines else ""
                warning = " [warning]" if item["severity"] == "warning" else ""
                print(f"  {item['status']} {item['id']}{warning} — {item['message']}{suffix}")
            for note in result["notes"]:
                print(f"  Line {note['line']} — {note['message']}")
        print(f"Overall {overall}")
    return {"PASS": 0, "FAIL": 1, "MANUAL": 2}[overall]


if __name__ == "__main__":
    raise SystemExit(main())
