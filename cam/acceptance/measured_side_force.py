"""Compare native helical edge forces with seven independent Al7030 milling records.

The companion JSON contains derived summaries of the CC BY 4.0 JUST_CAS_milling
V0 dataset by Li et al.; see its source metadata. Specify --raw-dir to regenerate
and verify those summaries against the original workbooks. All values are in mm,
N, minutes and radians unless stated otherwise.
"""
import argparse
import hashlib
import json
import math
import statistics
import subprocess
from pathlib import Path
from xml.etree.ElementTree import iterparse
from zipfile import ZipFile

TEETH = 4
RADIUS = 3.0
HELIX = math.radians(48)
SAMPLE_HZ = 50_000
NS = '{http://schemas.openxmlformats.org/spreadsheetml/2006/main}'


def summarize(path, reference):
    if hashlib.sha256(path.read_bytes()).hexdigest() != reference['sha256']:
        raise ValueError(f'File checksum mismatch for {path.name}')
    forces = []
    with ZipFile(path) as book, book.open('xl/worksheets/sheet1.xml') as stream:
        for _, row in iterparse(stream, events=['end']):
            if row.tag != NS + 'row':
                continue
            cells = list(row)[:3]
            if row.get('r') == '1':
                if [c.findtext('.//' + NS + 't') for c in cells] != ['Fx', 'Fy', 'Fz']:
                    raise ValueError(f'Unexpected channels in {path.name}')
            else:
                forces.append(tuple(float(c.findtext(NS + 'v')) for c in cells))
            row.clear()
    if len(forces) != 50_000:
        raise ValueError(f'Unexpected record length in {path.name}')
    per_rev = round(60 * SAMPLE_HZ / reference['rpm'])
    forces = forces[:len(forces) // per_rev * per_rev]
    magnitudes = [math.hypot(*xyz) for xyz in forces]
    maxima = [max(magnitudes[i:i + per_rev]) for i in range(0, len(forces), per_rev)]
    return dict(samples=len(forces), mean=[statistics.mean(ax) for ax in zip(*forces)],
                peak=max(maxima), median=statistics.median(maxima))


def fit(slots):
    # The mean shear term integrates cos²(theta) on the leading half for XY
    # and cos(theta) for Z. Edge terms integrate cos(theta) for XY and 1 for Z.
    # Phase shifts from helix average out. The physical edge per dz is sec(beta).
    feeds = [row['feed'] / (TEETH * row['rpm']) for row in slots]
    x, y, z = [statistics.linear_regression(feeds, axis)
               for axis in zip(*(row['mean'] for row in slots))]
    # Calibration records are all ap=1. Channel signs here follow the positive
    # tangential drag / inward radial convention. The peak metric is a vector norm.
    c = [4 * y.slope / TEETH, -4 * x.slope / TEETH, math.pi * z.slope / TEETH]
    e = [math.pi * y.intercept, -math.pi * x.intercept, 2 * z.intercept]
    return c, [k * math.cos(HELIX) / TEETH for k in e]


def predict(binary, row, shear, edge, slices, phases):
    ap, ae = row['ap'], row['ae']
    dz = ap / slices
    stations = []
    for i in range(slices):
        height = dz * (i + 0.5)
        stations.append(dict(radiusMm=RADIUS, heightMm=height,
                             phaseOffsetRad=height * math.tan(HELIX) / RADIUS,
                             normal=[1, 0], widthMm=dz, edgeLengthMm=dz / math.cos(HELIX),
                             passageFraction=1 / TEETH))
    teeth = [dict(phaseOffsetRad=i * math.tau / TEETH, stations=stations) for i in range(TEETH)]
    # Only the first ap mm of flute is in stock. The extra modeled clearance
    # above the billet has no bearing on this lateral cut.
    tool = dict(shape='flat', radius=RADIUS, fluteLength=ap + 1)
    packet = {
        'moves': [{'from': [-10, 0, -ap], 'to': [10, 0, -ap], 'dir': 1, 'kind': 'cut', 'tool': tool}],
        'stock': {'min': {'x': -20, 'y': -20, 'z': -8}, 'max': {'x': 20, 'y': ae - RADIUS, 'z': 0}},
        'forceModels': {'mill': {'tool': tool, 'rotation': 'clockwise', 'teeth': teeth,
                                 'coefficients': {'shearNPerMm2': shear, 'edgeNPerMm': edge}}},
        'samples': [{'index': 0, 'fraction': 0.5, 'force': {'model': 'mill', 'rpm': row['rpm'],
                                                            'feedMmMin': row['feed'], 'phases': phases}}],
    }
    result = json.loads(subprocess.check_output([str(binary)], input=json.dumps(packet).encode()))
    if 'error' in result:
        raise ValueError(result['error'])
    return result['results'][0]['force']


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary', type=Path, default=Path('target/release/chipwise-engagement'))
    p.add_argument('--raw-dir', type=Path, help='directory of original .xlsx records for checksum verification')
    p.add_argument('--slices', type=int, default=80)
    p.add_argument('--phases', type=int, default=5760)
    args = p.parse_args()
    data = json.loads(Path(__file__).with_name('measured_side_force.json').read_text())
    records = data['records']
    if args.raw_dir:
        for name, reference in records.items():
            observed = summarize(args.raw_dir / (name + '.xlsx'), reference)
            values = [*observed['mean'], observed['peak'], observed['median'], observed['samples']]
            expected = [*reference['mean'], reference['peak'], reference['median'], reference['samples']]
            if any(abs(a - b) > 1e-8 for a, b in zip(values, expected)):
                raise ValueError(f'Processed values differ for {name}')
    shear, edge = fit([records[name] for name in data['calibration']])
    print('Shear [t,r,a] N/mm²', [round(k, 4) for k in shear])
    print('Edge [t,r,a] N/mm', [round(k, 4) for k in edge])
    print('Record    Measured peak N  Predicted peak N    Error N  Error %  Median revolution peak N  Mean component magnitude error XYZ (N)')
    for name in data['held_out']:
        row = records[name]
        result = predict(args.binary, row, shear, edge, args.slices, args.phases)
        peak = result['peakNormN']
        error = peak - row['peak']
        component_errors = [abs(p) - abs(m) for p, m in zip(result['mean']['forceWorldN'], row['mean'])]
        print(f'{name:8}  {row["peak"]:15.2f}  {peak:16.2f}  {error:9.2f}  {100*error/row["peak"]:7.2f}'
              f'  {row["median"]:24.2f}  {[round(e, 2) for e in component_errors]}')


if __name__ == '__main__':
    main()
