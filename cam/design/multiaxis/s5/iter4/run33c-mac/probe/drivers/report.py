import json
from pathlib import Path

root=Path(__file__).resolve().parent
def read(relative):
    return json.loads((root/relative).read_bytes())
summ=read('summary.json')
kernel=read('kernel_cost.json')
proof=read('exact-travel-proof.json')
names=['Manifold L2 bridge 1','Manifold L2 bridge 2','Mold L11 pinch']
labels=['manifold-l2-bridge-1','manifold-l2-bridge-2','mold-l11-pinch']

def table(header, rows):
    return '\n'.join(['| '+' | '.join(header)+' |',
        '| '+' | '.join(['---']+['---:']*(len(header)-1))+' |',
        *['| '+' | '.join(map(str,row))+' |' for row in rows]])

def xyz(a, units=''):
    return '—' if a is None else ' / '.join(f'{x:.3f}{units}' for x in a)

def both(a,b):
    return f'{a:.3f} / {b:.3f}'

def count_length(row, name):
    return f'{row[f"new_{name}_count"]} / {row[f"new_{name}_mm"]:.3f}'

parts=['# Run 33c · Free-heading bites',
    'The scratch replay cleared every cell of the three fixed target masks. Independent R/64 sampled-disc replay '
    'reproduced the full removal on all three. All patches passed the half-area bar. This completes the offline '
    'experiment. The planner and production sources have an empty diff against the Run 32 default.',
    '## Coverage and feed cost',
    table(['Patch','Bite / kernel clear (mm²)','Bites / chained','Bite length p50 / max (mm)',
           'Added cut mm / s','Added retrace + return mm / s','Bite total (s)','Kernel strokes',
           'Kernel stroke mm / s','Kernel exact back-off mm / s','Kernel cut + back-off (s)','Kernel all fed (s)'],
          [[n,both(s['cleared_mm2'],s['eligible_denominator_mm2']),f'{s["accepted_bites"]} / {s["chain_bites"]}',
            xyz(s['bite_length_p50_max_mm']),both(s['cut_mm'],s['cut_s']),both(s['retrace_mm'],s['retrace_s']),
            f'{s["cut_s"]+s["retrace_s"]:.3f}',k['stroke_count'],both(k['length_mm'],k['cut_s']),
            both(k['backoff_mm'],k['backoff_s']),f'{k["cut_plus_backoff_s"]:.3f}',f'{k["all_fed_s"]:.3f}']
           for n,s,k in zip(names,summ,kernel)]),
    f'Times divide length by the archived operation feed of {summ[0]["feed"]:.3f} mm/min. The estimates omit '
    'acceleration and rapid time. For each contributing kernel stroke, exact back-off is the initial fed reverse along '
    'that same stroke. Kernel all-fed time adds other fed moves through to the next frozen kernel stroke, whether '
    'that stroke contributes to the patch or not. Our travel includes the exact forward or reverse sweeps that '
    'restore the frozen pass-end pose. [Kernel stroke and outgoing-move ledger](/private/tmp/s5-run33c/kernel_cost.json)',
    table(['Patch','Reverse own bites (mm)','Between stations (mm)','Return to pass end (mm)','Prior-edge travel proof (chords)',
           'Kernel other fed (mm)','Kernel rapid (mm)'],
          [[n,*(f'{s[k]:.3f}' for k in ('bite_retrace_mm','station_retrace_mm','station_return_mm')),
             p['exact_travel_chords'],f'{k["other_fed_mm"]:.3f}',f'{k["rapid_outgoing_mm"]:.3f}']
           for n,s,k,p in zip(names,summ,kernel,proof)]),
    'Every inserted travel chord matched an already executed full-height floor cut edge in both endpoints. '
    'The three tests start from the same stock and are scored independently. [Exact-travel proof](/private/tmp/s5-run33c/exact-travel-proof.json)',
    '## Chronology and bite selection',
    'The harness uses the frozen Run 33b winning plans before motion processing on the target floors and the '
    'default emitted sweeps on prior floors. The Run 33b trace reproduced all 15 prefix after-paths and tags. '
    'Each bordering pass is handled at its commit. The starting pose is its end. The eligible stations are its '
    'bordering vertices and every vertex created by its accepted bites. The nearest station is the one with shortest '
    'travel along those exact swept edges. Failed probes do not move the tool. Each accepted bite is stamped in both '
    'stock representations and reversed along its own edges. Stations can be revisited in another sweep after '
    'stock changes. An epoch stops on an exhausted target or a complete sweep without a qualifying bite. '
    'The successful epochs in this trial consumed their remaining targets during a sweep. '
    '[Baseline path parity](/private/tmp/s5-run33b/inputs/default/parity.json)',
    'From a stop the first chord tries the whole circle at 5° spacing. It is chosen by target-cell removal from '
    'the certified offers at or below the aim, with section removal and aim proximity as tie-breakers. '
    'Subsequent chords try R/16 and R/32 and up to ±15° of steering within the R/4 minimum turn radius. '
    'An outward offer is redirected along the boundary tangent inside the declared band while the protected, '
    'climb, and load certificates still hold. Crossings are measured only. A normal bite that stops on load before '
    'the four-cell minimum can retry with recorded 1.25× allowance under the 1% level length cap.',
    '## Engagement and allowance',
    f'The aim is **{summ[0]["aim_deg"]:.6f}°**, with a normal ceiling of {1.10*summ[0]["aim_deg"]:.6f}° '
    f'and a finishing ceiling of {1.25*summ[0]["aim_deg"]:.6f}°. The patch columns use length-weighted '
    'p50 / p95 / max at disc stations that first remove a fixed target cell in the corresponding chronological '
    'stock replay. Full-stroke figures include all stations of the contributing cuts.',
    table(['Patch','Bite patch p50 / p95 / max','Kernel patch p50 / p95 / max','Bite full p50 / p95 / max',
           'Kernel full p50 / p95 / max','Largest first-chord peak','New allowance mm / level share'],
          [[n,xyz(s['angles']['patch_removing'],'°'),xyz(s['kernel']['patch_removing_engagement_deg'],'°'),
            xyz(s['angles']['full'],'°'),xyz(s['kernel']['full_stroke_engagement_deg'],'°'),
            f'{s["worst_first_peak"]:.3f}°',f'{s["finishing_mm"]:.3f} / {s["finishing_share_pct"]:.4f}%']
           for n,s in zip(names,summ)]),
    '## Refusals and crossings',
    'Each failed station attempt is attributed to its limiting check. The separate first-heading aim column '
    'counts normal-limit chords that were offered above the stricter first-chord aim, including offers at stations '
    'that found another heading. Crossing counts are same-family evaluator counts for the target floor, with '
    'before and after measured on the same pre-motion path.',
    table(['Patch','Station attempts','Load','Direction','Protected','No removal','Below minimum','First offers over aim',
           'Accepted slide chords','Same-family crossings before → after','Between-family before → after'],
          [[n,s['stations'],*(s['refusals'].get(k,0) for k in ('load','direction','protected','no_removal','termination_minimum')),
            s['counts']['offers'].get('above_aim',0),s['counts']['accepted_slide_chords'],
            *[' → '.join(str(d[k]) for d in s['family_crossings'])
              for k in ('same_family_cut_crossings','between_family_cut_crossings')]] for n,s in zip(names,summ)]),
    'No station was refused by either exact retrace or the allowance budget. The completed dry sweeps before full '
    'coverage numbered 18, 44, and 7 on bridge 1, bridge 2, and the pinch, respectively.',
    '## Later original chords',
    'Later original floor chords were checked against their own chronological baseline and against the '
    'bite-stamped stock. Lower-floor cuts were counted separately because their engagement probes are below '
    'the interval removed by these bites. Independent planar replay also preserved wrong-direction and '
    'unrecorded above-normal lengths exactly. Its raw inflated link counter reports the exact-sweep travel '
    'separately from the nominal radius proof.',
    table(['Patch','Same-floor chords compared','Later lower-floor chords','New section fails count / mm',
           'New scheduled fails count / mm','New section-or-scheduled fails count / mm',
           'Non-climb mm','Unrecorded over normal mm','Inflated link warnings'],
          [[n,s['later_chords']['compared'],s['later_chords']['lower_z_floor_chords'],
            *(count_length(s['later_chords'],k) for k in ('section','scheduled','combined')),
            *[' → '.join(f'{d[k]:.6f}' for d in s['independent']) for k in ('non_climb_mm','over_normal_unrecorded_mm')],
            ' → '.join(str(d['uncleared_link_chords']) for d in s['independent'])] for n,s in zip(names,summ)]),
    '## Machinist views',
    '\n'.join(f'- [{n}]({label}.png)' for n,label in zip(names,labels)),
    'Scratch source, fixed masks, replay paths and witness ledgers are under [/private/tmp/s5-run33c](/private/tmp/s5-run33c). '
    'The scratch rule’s literal scan found no fixture names, dimensions, depth or coordinates.',
]
(root/'closed.md').write_text('\n\n'.join(parts)+'\n')
