# S5 run 22L6

## Wall loss trace

Opposite-wall offsets meeting along the middle account for **10.20 mm² of 1,690.99 mm²** of Wall's reachable residue on Mold L11 and **zero traced area** on Bracket L3–L6. Converging gaps account for another 209.12 mm² on Mold. The largest losses came from the field visit budget and the remaining wall skins.

- **Bracket L3, L4 and L5.** Wall left a long, shallow skin with 0.352 mm peak excess. The 1.5 mm tracker lattice had no remaining site within cutter reach of approximately 21 mm² and 75–76 mm of over-tolerance wall per level. L3 and L5 had no live lattice sites anywhere at termination, and L4 retained a single retired site. The exact-wall offers also recorded three, four, and two scheduled-arrival refusals respectively, plus a separate uncertified wall approach on L5. The spatial trace links only the immediate start neighbourhood to those refusals. The long skin extended well beyond it.
- **Bracket L6.** Scheduled arrival and transfer refusals cluster around the corners. The arrival category accounts for 5.96 of 7.09 mm² and 27.05 of 36.95 mm of affected wall. Four exact-wall passes did run. The scheduled wall recovery returned the air-span arrival refusal 28 times before the schedule ended.
- **Mold L11.** The Wall tracker hit the 96-visit guard twice, retiring components with 392 and 192 sites, and retired an 11-site component without an adjoining clear face. Two large planner gap records cover 1,644.99 and 55.93 mm² on the planner raster, with a shared generic field-refusal message. The trace identifies the retirement stages behind that message. There were 73 tracked cleared-bank ends, but the independent residue close to those ends was 5.42 mm². The large remaining lobes span the retired components. The tables assign their narrower geometric subregions separately.

The trace adds diagnostics behind `S5_TRACE_LEVEL_GEOMETRY=1`. On all five levels, the tracked plans reproduced the previous Wall replay's motion, pass and lead tags, gaps, and fallbacks exactly. The independent replay supplied the final reachable raster and each over-tolerance wall sample with its length and peak normal excess. The reported wall length includes the retained buffer used by the reachability measure and is scored separately from the residue area.

The labels are spatial attributions. Competing offset normals must be within one field pitch of equal distance, with a remaining field site in cutter reach. Parallel opposing normals agree to one replay cell of lateral deviation over a cutter radius. Nonparallel opposing normals mark convergence. A corner has its ideal wall-normal cutter centre outside the dumped centre domain by more than the declared band plus one replay cell. Start and clip witnesses come from recorded refusals and cleared-bank ends within the cutter radius plus one field pitch. A retirement or missing-site label uses the final lattice within cutter reach, with one replay cell of raster allowance. The assignment tests corner geometry first, then competing offsets, starts, clips, retired sites and missing sites. This locates the loss mechanisms at raster resolution and leaves any remaining ambiguity visible as unresolved. The exact-wall refusals were counted from planner events independently of the spatial attribution.

[Cause ledger](causes.csv) · [Trace and replay script](trace.py)

![Bracket L3 reachable residue by cause](bracket-l3-causes.png)

![Mold L11 reachable residue by cause](mold-l11-causes.png)

### Bracket L3

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.000 | 0.094 | 0.352 |
| Clipped at cleared bank | 0.949 | 3.357 | 0.352 |
| Start or arrival refusal | 0.132 | 0.843 | 0.258 |
| No remaining field site | 21.182 | 75.665 | 0.352 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **22.263** | **79.960** | **0.352** |

### Bracket L4

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.000 | 0.000 | 0.000 |
| Clipped at cleared bank | 0.949 | 3.535 | 0.352 |
| Start or arrival refusal | 0.158 | 1.030 | 0.258 |
| No remaining field site | 21.146 | 75.316 | 0.352 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **22.254** | **79.882** | **0.352** |

### Bracket L5

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.000 | 0.000 | 0.000 |
| Clipped at cleared bank | 0.835 | 2.904 | 0.352 |
| Start or arrival refusal | 0.369 | 1.218 | 0.352 |
| No remaining field site | 21.313 | 75.878 | 0.352 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **22.518** | **80.000** | **0.352** |

### Bracket L6

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.220 | 4.009 | 0.445 |
| Clipped at cleared bank | 0.729 | 4.498 | 0.305 |
| Start or arrival refusal | 5.959 | 27.045 | 0.539 |
| No remaining field site | 0.185 | 1.395 | 0.211 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **7.093** | **36.947** | **0.539** |

### Mold L11

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 10.195 | 0.468 | 32.367 |
| Converging gap | 209.118 | 48.097 | 38.648 |
| No legal normal centre | 31.579 | 11.952 | 1.008 |
| Clipped at cleared bank | 5.423 | 0.000 | 0.000 |
| Start or arrival refusal | 0.000 | 0.000 | 0.000 |
| No remaining field site | 120.006 | 52.960 | 1.664 |
| Field handoff retired | 1314.668 | 148.936 | 40.430 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **1690.989** | **262.413** | **40.430** |
