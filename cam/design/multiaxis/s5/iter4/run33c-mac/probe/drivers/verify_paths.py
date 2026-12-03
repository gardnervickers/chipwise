"""Verify all inserted replay links against a prior exact floor cut edge."""
import hashlib
import json
from math import dist, isclose
from pathlib import Path

root = Path(__file__).resolve().parent

def read(p):
    return json.loads(Path(p).read_bytes())

def xyz(p):
    return p['x'], p['y'], p['z_chart_depth']

def check(subject):
    m = read(root/'inputs'/f'{subject}.json')
    store = root/'results'/subject
    orig = read(Path(m['commit_directory'])/f'level-{m["level"]}-after.json')['after_path']
    path = read(store/'path.json')
    data = read(store/'result.json')
    depth = read(Path(m['commit_directory'])/f'section-{m["level"]}.json')['depth']
    bites = {i for bite in data['bites'] for i in range(bite['first_chord'],bite['last_chord']+1)}
    index = 0
    prior_edges = set()
    checked = 0
    length = 0
    for i,b in enumerate(path):
        original = index < len(orig) and orig[index] == b
        index += int(original)
        if i == 0:
            assert original
            continue
        a = path[i-1]
        edge = tuple(sorted((xyz(a),xyz(b))))
        if b['kind'] in ('Cut','WallContour') and all(abs(p['z_chart_depth']-depth)<1e-8 for p in (a,b)):
            prior_edges.add(edge)
            assert original != (i in bites), (subject,i)
        if not original and i not in bites:
            assert b['kind']=='Link' and edge in prior_edges, (subject,i,b)
            checked += 1
            length += dist(*edge)
    assert index == len(orig)
    assert isclose(length,data['retrace_mm'],rel_tol=1e-9)
    return dict(subject=subject,exact_travel_chords=checked,exact_travel_mm=length,
                path_sha256=hashlib.sha256((store/'path.json').read_bytes()).hexdigest())

proof=[check(s) for s in ('manifold-1','manifold-2','mold-1')]
(root/'exact-travel-proof.json').write_text(json.dumps(proof,indent=2)+'\n')
print(json.dumps(proof,indent=2))
