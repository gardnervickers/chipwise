from collections import Counter, defaultdict
import json
import math
from pathlib import Path
import statistics

root=Path(__file__).resolve().parent
subjects=['manifold-1','manifold-2','mold-1']

def read(path):
    return json.loads(path.read_bytes())

def percentiles(weights):
    if not weights:
        return None
    total=sum(weights.values())
    values=sorted(weights.items())
    percent=[]
    for target in (0.50,0.95):
        count=0.0
        for angle,length in values:
            count+=length
            if count >= target*total:
                percent.append(angle)
                break
    return [*percent,values[-1][0]]

def measure(subject):
    r=root/'results'/subject
    src=read(root/'inputs'/f'{subject}.json')
    d=read(r/'result.json')
    selected=defaultdict(list)
    cut_by_chord={}
    for bite in d['bites']:
        for c,(p,q) in enumerate(zip(bite['points'],bite['points'][1:]),bite['first_chord']):
            cut_by_chord[c]=(p,q)
        assert bite['last_chord']==bite['first_chord']+len(bite['points'])-2
    modified=False
    with (r/'run.log').open() as f:
        for line in f:
            if line.startswith('BITE_MODIFIED_TRACE'):
                modified=True
            if not modified or not line.startswith('BITE_LOAD '):
                continue
            _,chord,index,ang,wrong,weight,*xy=line.split()
            c=int(chord)
            if c in cut_by_chord:
                selected[c].append((int(index),float(ang),int(wrong),float(weight),list(map(float,xy))))
    assert set(selected)==set(cut_by_chord),(subject,set(cut_by_chord)-set(selected))
    full,patch=Counter(),Counter()
    live=list(map(tuple,src['cells_mm']))
    full_length=0.
    left=0.
    radius=src['radius_mm']
    for chord in sorted(selected):
        samples=selected[chord]
        assert [i for i,*_ in samples]==list(range(1,len(samples)+1))
        for _,angle,wrong,weight,p in samples:
            full[angle]+=weight
            full_length+=weight
            left+=bool(wrong)*weight
            old=len(live)
            live=[q for q in live if math.dist(q,p)>radius]
            if len(live)<old:
                patch[angle]+=weight
    assert math.isclose(full_length,d['cut_mm'],rel_tol=2e-7,abs_tol=1e-8)
    pitch=d['pitch_mm']
    area=(d['target_cells']-len(d['remaining_cells_mm']))*pitch**2
    lengths=[i['length_mm'] for i in d['bites']]
    assert sum(i['removed_cells'] for i in d['bites'])+len(d['remaining_cells_mm'])==d['target_cells']
    refusal=Counter(i['refusal'] for i in d['stations'] if i['refusal'])
    assert sum(refusal.values())+len(d['bites'])==len(d['stations'])
    assert all(b['first_peak_deg']<=d['aim_deg'] for b in d['bites'])
    assert d['dry_sweeps'] <= d['sweeps']
    assert math.isclose(sum(b['swept_access_mm'] for b in d['bites']),d['station_retrace_mm'],abs_tol=1e-8)
    assert math.isclose(d['cut_mm'],d['bite_retrace_mm'],abs_tol=1e-8)
    angles=dict(full=percentiles(full),patch_removing=percentiles(patch),wrong_side_mm=left,
                independent_patch_samples_cut_length_mm=sum(patch.values()),
                independently_sampled_cells_cleared=len(src['cells_mm'])-len(live))
    later=dict(d['later_chords'])
    later['witnesses']=len(later['witnesses'])
    trail=read(r/'path.json')
    raw=read(Path(src['commit_directory'])/f'level-{src["level"]}-after.json')['after_path']
    i=0
    for point in trail:
        if i<len(raw) and raw[i]==point:
            i+=1
    assert i==len(raw),(i,len(raw))
    return dict(subject=subject,passes=d['bordering_passes'],stations=len(d['stations']),
                original_stations=d['original_stations'],chain_stations=d['chain_stations'],
                sweeps=d['sweeps'],dry_sweeps=d['dry_sweeps'],feed=d['cut_feed_mm_min'],
                chain_bites=sum(b['station_index'] is None for b in d['bites']),
                worst_first_peak=max((b['first_peak_deg'] for b in d['bites']),default=None),
                starts_at_pass_end=sum(s['index']==s['pass_end'] for s in d['stations']),
                accepted_bites=len(lengths),
                accepted_at_pass_end=sum(b['station_index']==b['pass_end'] for b in d['bites']),
                bite_length_p50_max_mm=[statistics.median(lengths),max(lengths)] if lengths else None,
                target_cells=d['target_cells'],covered_pixels=d['target_cells']-len(d['remaining_cells_mm']),
                cleared_mm2=area,cleared_percent=100*area/src['area_mm2'],eligible_denominator_mm2=src['area_mm2'],
                aim_deg=d['aim_deg'],centre_band_mm=d['centre_band_mm'],cut_mm=d['cut_mm'],cut_s=60*d['cut_mm']/d['cut_feed_mm_min'],
                retrace_s=60*d['retrace_mm']/d['cut_feed_mm_min'],
                bite_retrace_mm=d['bite_retrace_mm'],station_retrace_mm=d['station_retrace_mm'],
                station_return_mm=d['station_return_mm'],retrace_mm=d['retrace_mm'],
                finishing_mm=d['finishing_mm'],
                finishing_share_pct=100*(d['finishing_mm']+d['base_finishing_mm'])/(d['cut_mm']+d['base_cut_mm']),
                refusals=dict(refusal),kernel={k:v for k,v in src['kernel'].items() if 'engagement' in k},angles=angles,
                counts=d['counts'],later_chords=later,
                family_crossings=[{k:v for k,v in read(r/q).items() if k in ('same_family_cut_crossings','between_family_cut_crossings')} for q in ('baseline-orderliness.json','orderliness.json')],
                independent=[read(r/q) for q in ('baseline-verification.json','verification.json')],
                elapsed_s=d['elapsed_s'])

out=[measure(p) for p in subjects]
(root/'summary.json').write_text(json.dumps(out,indent=2)+'\n')
for x in out:
    print(x['subject'],x['cleared_mm2'],x['cleared_percent'],x['accepted_bites'],x['bite_length_p50_max_mm'],x['angles'])
