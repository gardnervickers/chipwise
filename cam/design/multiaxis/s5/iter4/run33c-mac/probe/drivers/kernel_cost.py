"""Back-off accounting for the exact Run 33 fixed-mask kernel strokes."""
import csv
import json
from pathlib import Path
from math import dist, isclose
from collections import Counter

root = Path(__file__).resolve().parent
reference = Path('/private/tmp/s5-run30/kernel-starts/measurements.csv')
with reference.open() as f:
    table = list(csv.DictReader(f))

def read(p):
    return json.loads(Path(p).read_bytes())

def point(p):
    return p['x'], p['y'], p['z_chart_depth']

def measure(subject):
    manifest = read(root/'inputs'/f'{subject}.json')
    model = read(manifest['posted_model'])['planner_model']
    frozen = read(manifest['frozen_level'])['before_path']
    k = manifest['kernel']
    rows = {
        (int(r['stroke_first_chord']),int(r['stroke_last_chord'])):r
        for r in table if r['sample']==manifest['sample'] and int(r['level'])==manifest['level']
        and int(r['patch'])==manifest['patch']
    }
    selected = []
    for first,last in k['pass_chord_ranges']:
        row = rows[first,last]
        length = sum(dist(point(frozen[c-1]),point(frozen[c])) for c in range(first,last+1))
        assert isclose(length,float(row['stroke_length_mm']),rel_tol=1e-8)
        selected.append(dict(first=first,last=last,length_mm=length,
            backoff_mm=float(row['outgoing_backoff_mm']),
            other_outgoing_mm=float(row['outgoing_travel_mm']),
            fed_outgoing_mm=sum(dist(point(frozen[c-1]),point(frozen[c]))
                for c in range(last+1,int(row['next_stroke_first_chord'])) if frozen[c]['kind'] in ('Link','Lead')),
            rapid_outgoing_mm=sum(dist(point(frozen[c-1]),point(frozen[c]))
                for c in range(last+1,int(row['next_stroke_first_chord'])) if frozen[c]['kind'] in ('Rapid','Retract')),
            transition=row['transition'],
            next_chord=int(row['next_stroke_first_chord'])))
    assert k['pass_count']==len(selected)
    totals={field:sum(row[field] for row in selected) for field in ('length_mm','backoff_mm','other_outgoing_mm','fed_outgoing_mm','rapid_outgoing_mm')}
    assert isclose(totals['length_mm'],k['full_stroke_length_mm'],rel_tol=1e-8)
    feed=model['cut_feed_mm_min']
    return dict(subject=subject,stroke_count=len(selected),**totals,
                cut_s=60*totals['length_mm']/feed,backoff_s=60*totals['backoff_mm']/feed,
                cut_plus_backoff_s=60*(totals['length_mm']+totals['backoff_mm'])/feed,
                other_fed_mm=totals['fed_outgoing_mm']-totals['backoff_mm'],
                all_fed_s=60*(totals['length_mm']+totals['fed_outgoing_mm'])/feed,
                transitions=Counter(row['transition'] for row in selected),rows=selected)

values=[measure(subject) for subject in ('manifold-1','manifold-2','mold-1')]
(root/'kernel_cost.json').write_text(json.dumps(values,indent=2)+'\n')
for row in values:
    print({k:v for k,v in row.items() if k!='rows'})
