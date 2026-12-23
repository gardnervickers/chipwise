"""Literal LinuxCNC decoding for three axes and the benchmark's X-table subset."""
from dataclasses import dataclass
import math
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check_ngc import Program, WORD, parse_block, split_comments  # noqa: E402


@dataclass
class Interval:
    a: tuple
    b: tuple
    a_angle: float
    b_angle: float
    block: object


class Unsupported(ValueError):
    pass


def decode(text, rotary):
    """Decode nominal work-coordinate motion and retain exact source lines.

    The parent acceptance reader owns modal XYZ and canned cycles. This
    adapter adds only A around work X and literal G93. No changing A on an
    arc or canned cycle, rotary G53, tilted frame, TCP or machine offsets.
    """
    program = Program()
    turns = {}
    before = None if rotary else 0.
    inverse_time = False
    percent = []
    for line, raw in enumerate(text.splitlines(), 1):
        try:
            code, _ = split_comments(raw)
            if not code:
                continue
            if code == "%":
                percent.append(line)
                continue
            if program.end:
                raise ValueError("extraneous block after program end")
            rotary_word = None
            g93 = False
            words = []
            consumed = 0
            for token in WORD.finditer(code):
                if token.start() != consumed:
                    raise ValueError("unexpected literal")
                consumed = token.end()
                letter, value = token.groups()
                value = float(value)
                if not math.isfinite(value) or abs(value) > 1e12:
                    raise ValueError("out-of-range word")
                if letter == "A":
                    if not rotary or rotary_word is not None:
                        raise ValueError("unexpected or repeated A word")
                    rotary_word = value
                elif letter == "G" and value == 93:
                    if not rotary or g93:
                        raise ValueError("unexpected or repeated G93")
                    g93 = True
                else:
                    words.append(token.group())
            if consumed != len(code):
                raise ValueError("unparsed G-code")
            axes, gs, ms = parse_block("".join(words))
            if g93 and 94 in gs:
                raise ValueError("conflicting G93/G94 feed modes")
            if g93 or 94 in gs:
                inverse_time = g93
            incremental = program.incremental if not {90, 91} & gs else 91 in gs
            after = before
            if rotary_word is not None:
                if {28, 53} & gs or incremental:
                    raise ValueError("A move requires absolute work coordinates")
                after = rotary_word
            old_mode = program.mode
            old_count = len(program.motions)
            program.execute(line, axes, gs, ms)
            if rotary_word is not None and program.mode not in {0, 1}:
                raise ValueError(f"A on unsupported motion mode G{program.mode:g}")
            if rotary_word is not None and before != after and len(program.motions) == old_count:
                if set(axes) & {"X", "Y", "Z"}:
                    raise ValueError("combined A and unrecorded linear move")
                if not gs.intersection({0, 1}) and old_mode != program.mode:
                    raise ValueError("ambiguous A move")
                program.record(line, program.mode, program.mode == 0,
                               (program.position, program.position), 0.)
            if inverse_time and any(not motion.rapid for motion in program.motions[old_count:]):
                if "F" not in axes or axes["F"] <= 0:
                    raise ValueError("inverse-time feed requires a fresh positive F")
                if program.mode != 1:
                    raise ValueError("inverse-time mode is only qualified for linear feeds")
            turns[line] = (before, after)
            before = after
        except ValueError as error:
            raise Unsupported(f"NC line {line}: {error}") from error
    if percent and (len(percent) != 2 or percent[0] != 1):
        raise Unsupported("Malformed percent delimiters")
    if not program.end and len(percent) != 2:
        raise Unsupported("Expected M2/M30 or paired percent delimiters")
    return program, turns


def intervals(program, turns):
    """Yield qualified work-frame intervals and count controller-managed legs."""
    result, unresolved = [], []
    for motion in program.motions:
        angles = turns[motion.line]
        if motion.machine or any(item is None for item in angles):
            unresolved.append(motion)
            continue
        for a, b in zip(motion.points, motion.points[1:]):
            if not all(item is not None and math.isfinite(item) for item in (*a, *b)):
                unresolved.append(motion)
            elif a != b or angles[0] != angles[1]:
                result.append(Interval(a, b, *angles, motion))
    return result, unresolved


def trajectory(interval, radius, spacing):
    """Number of subdivisions bounded by combined linear and rotary travel."""
    length = math.dist(interval.a, interval.b)
    length += radius * abs(math.radians(interval.a_angle - interval.b_angle))
    return length, max(1, math.ceil(length / spacing))
