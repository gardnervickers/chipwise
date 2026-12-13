#!/usr/bin/env python3
"""Create baseline and controlled variants for the plate lead and seam study."""

import argparse
import copy
import json
from pathlib import Path

EDITS = {
    'boss-seam': {'Finish boss wall': {'start_point': [22.0, 29.0]}},
    'boss-overlap': {'Finish boss wall': {'lead_overlap_mm': 2.0}},
    'boss-conventional': {'Finish boss wall': {'cut_direction': 'conventional'}},
    'wall-shaped-leads': {
        'Finish boss wall': {
            'lead_in_radius_mm': 0.75,
            'lead_in_sweep_deg': 60.0,
            'lead_in_line_mm': 0.5,
            'lead_in_vertical_radius_mm': 0.5,
            'lead_out_different': True,
            'lead_out_radius_mm': 1.0,
            'lead_out_sweep_deg': 45.0,
        },
        'Finish keyway walls': {'lead_in_radius_mm': 5.0},
        'Finish edge relief walls': {
            'start_point': [88.0, 41.0],
            'lead_overlap_mm': 2.0,
        },
    },
    'open-direction': {'Finish edge relief walls': {'cut_direction': 'conventional'}},
    'zero-lead': {'Finish keyway walls': {'lead_in_radius_mm': 0.0}},
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('recipe', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    baseline = json.loads(args.recipe.read_text())
    args.output.mkdir(parents=True, exist_ok=True)
    for name, edits in {'baseline': {}, **EDITS}.items():
        recipe = copy.deepcopy(baseline)
        settings_by_name = {op['name']: op['settings'] for op in recipe['operations']}
        for operation, settings in edits.items():
            settings_by_name[operation].update(settings)
        (args.output / f'{name}.json').write_text(json.dumps(recipe, indent=2) + '\n')


if __name__ == '__main__':
    main()
