#!/usr/bin/env python3
"""Summarize posted entry, exit and cut geometry in exported plate runs."""

import argparse
import csv
import hashlib
import itertools
import json
import math
from collections import Counter, defaultdict
from pathlib import Path


def groups(rows, field):
    return (list(group) for _, group in itertools.groupby(rows, lambda row: row[field]))


def point(row, end):
    return tuple(float(row[f'{axis}{end}']) for axis in 'xyz')


def rounded(values):
    return [round(value, 5) for value in values]


def angular_sweep(rows, center):
    def angle(p):
        return math.atan2(p[1] - center[1], p[0] - center[0])

    return math.degrees(sum(
        math.remainder(angle(point(row, 1)) - angle(point(row, 0)), math.tau)
        for row in rows
    ))


def arc_signature(rows):
    return [
        {
            'kind': group[0]['kind'],
            'shape': group[0]['motion'].split()[0],
            'start': rounded(point(group[0], 0)),
            'end': rounded(point(group[-1], 1)),
        }
        for group in groups(rows, 'line')
    ]


def read_run(directory):
    summary = json.loads((directory / 'summary.json').read_text())
    rows = defaultdict(list)
    with (directory / 'motion.csv').open() as stream:
        for row in csv.DictReader(stream):
            # Motion Debug arc text may contain commas after the coordinate fields.
            rows[row['operation']].append(row)

    operations = {}
    for operation in summary['operations']:
        name = operation['name']
        kind = operation['kind']
        op_rows = rows[operation['id']]
        if kind not in ('wall_finish', 'roughing') or not op_rows:
            continue
        segment_runs = list(groups(op_rows, 'kind'))
        motion = operation['motion']
        counts = Counter(
            f"{group[0]['kind']} {group[0]['motion'].split()[0]}"
            for group in groups(op_rows, 'line')
        )
        geometry = hashlib.sha256()
        for row in op_rows:
            if row['kind'] not in ('Cut', 'Lead', 'Ramp'):
                continue
            physical_fields = [
                row['kind'], row['tool'], point(row, 0), point(row, 1),
                row['motion'], row.get(None, []),
            ]
            geometry.update(json.dumps(physical_fields).encode())
            geometry.update(b'\n')
        operation_data = {
            'moves': dict(counts),
            'sampled_cut_and_entry_sha256': geometry.hexdigest(),
            'cut_and_entry_mm': round(motion['cut_mm'], 5),
            'decoded_s': round(motion['feed_s'] + motion['noncut_s'], 5),
            'machine_s': round(motion['machine_s'], 5),
            'removed_mm3': round(motion['removed_mm3'], 5),
        }
        if kind == 'roughing':
            ramps = [run for run in segment_runs if run[0]['kind'] == 'Ramp']
            descents = []
            for run in ramps:
                start, end = point(run[0], 0), point(run[-1], 1)
                horizontal = sum(
                    math.dist(point(row, 0)[:2], point(row, 1)[:2]) for row in run
                )
                descents.append({
                    'lines': len(list(groups(run, 'line'))),
                    'start': rounded(start),
                    'end': rounded(end),
                    'mean_downhill_deg': round(
                        math.degrees(math.atan2(start[2] - end[2], horizontal)), 3,
                    ),
                })
            operation_data['ramp_runs'] = descents
        else:
            readouts = operation['readouts']
            operation_data['limit_notes'] = readouts.get('limitNotes', [])
            operation_data['lead_outcomes'] = readouts.get('planningRecord', {}).get('leads', [])
            passes = []
            for index, run in enumerate(segment_runs):
                if run[0]['kind'] != 'Cut':
                    continue
                before = segment_runs[index - 1] if index else []
                after = segment_runs[index + 1] if index + 1 < len(segment_runs) else []
                record = {
                    'start': rounded(point(run[0], 0)),
                    'end': rounded(point(run[-1], 1)),
                    'lead_in': arc_signature(before) if before and before[0]['kind'] == 'Lead' else [],
                    'lead_out': arc_signature(after) if after and after[0]['kind'] == 'Lead' else [],
                }
                if name == 'Finish boss wall':
                    record['signed_sweep_deg'] = round(angular_sweep(run, (29.0, 29.0)), 5)
                passes.append(record)
            operation_data['passes'] = passes
        operations[name] = operation_data

    program = directory / 'plate.ngc'
    return {
        'program_sha256': hashlib.sha256(program.read_bytes()).hexdigest() if program.exists() else None,
        'stock_runs_sha256': hashlib.sha256((directory / 'stock-runs.csv').read_bytes()).hexdigest(),
        'omitted': summary['omitted'],
        'operation_outcomes': [
            outcome for outcome in summary['operation_outcomes'] if outcome['status'] != 'planned'
        ],
        'holds': {decision['setup']: decision.get('holds', []) for decision in summary['release']},
        'eligible': {decision['setup']: decision['eligible'] for decision in summary['release']},
        'posted_replay': summary['posted_replay'],
        'findings': summary['findings'],
        'pass_omissions': summary['pass_omissions'],
        'stock': summary['stock'],
        'operations': operations,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('runs', type=Path, nargs='+')
    args = parser.parse_args()
    print(json.dumps({run.name: read_run(run) for run in args.runs}, indent=2))


if __name__ == '__main__':
    main()
