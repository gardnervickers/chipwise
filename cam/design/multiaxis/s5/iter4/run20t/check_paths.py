#!/usr/bin/env python3
"""Compare the serialized motion and annotations in two S5 plan outputs."""

import argparse
from json import JSONDecoder, JSONDecodeError
from pathlib import Path
import re

WHITESPACE = re.compile(r"\s*")
FIELDS = (
    "after_path", "pass_tags", "lead_tags", "link_tags", "path_exceptions",
    "finish_stretches", "finish_stretch_mm", "gaps", "fallbacks", "incoming",
    "replay_source_entries", "swept_link_certificate_required", "link_checks",
)
LINK_CHECK_FIELDS = (
    "omitted_cut_chords", "omitted_entry_chords", "omitted_chords", "shortened_slot_entries",
)
DECODER = JSONDecoder()


def bytes_of_values(path):
    fields = raw_fields(path.read_text(encoding="utf-8"), FIELDS)
    checks = fields.get("link_checks")
    if checks and checks != b"null":
        fields["link_checks"] = raw_fields(checks.decode("utf-8"), LINK_CHECK_FIELDS)
    return fields


def raw_fields(raw, keys):
    fields = {}
    index = WHITESPACE.match(raw, 1).end()
    while raw[index] != "}":
        key, separator = DECODER.raw_decode(raw, index)
        separator = WHITESPACE.match(raw, separator).end()
        if raw[separator] != ":":
            raise JSONDecodeError("Expected a field value", raw, separator)
        begin = WHITESPACE.match(raw, separator + 1).end()
        _, end = DECODER.raw_decode(raw, begin)
        if key in keys:
            fields[key] = raw[begin:end].encode("utf-8")
        index = WHITESPACE.match(raw, end).end()
        if raw[index] == ",":
            index = WHITESPACE.match(raw, index + 1).end()
    return fields


def compare(reference, current):
    expected = sorted(reference.glob("level-*-after.json"))
    if not expected:
        raise ValueError(f"No levels in {reference}")
    for old in expected:
        target = current / old.name
        first, second = bytes_of_values(old), bytes_of_values(target)
        if "after_path" not in first:
            raise ValueError(f"{old.name} has no after_path")
        for field in FIELDS:
            if first.get(field) != second.get(field):
                raise ValueError(f"{old.name} has different {field}")
    print(f"{len(expected)} levels matched across {', '.join(FIELDS)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("current", type=Path)
    args = parser.parse_args()
    compare(args.reference, args.current)
