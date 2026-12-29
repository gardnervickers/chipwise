# Geometric scallop qualification

On these coupons, the optional crest target reduces measured crest where the tool reaches the surface and the imported geometry can represent the requested detail. Smaller programmed spacing can increase the number of cuts and modeled time. The imported mesh, form error, cutting access and sampled crest each need their own evidence.

## Matched target response

The 6 mm ball, 590 mm/min cutting feed, 40 mm/min plunge and ramp, 4,000 rpm, selected faces, blank and post are explicit. The three recipes in each group use zero stock to leave, default STEP import and 0.1 mm whole-job finish tolerance. Target mode applies a tighter operation-local finishing tolerance of half the request. This is a comparison of authored recipes through their normal planning, verification and release entry points. It includes the contact and fitting tolerance change as well as spacing.

| Coupon and strategy | Request | Decoded crest p95 / max (µm) | Cut passes | Modeled seconds | Minimum signed core CAD deviation (µm) |
| --- | ---: | ---: | ---: | ---: | ---: |
| S-curve, Parallel | 0.27 mm fixed | 7.22 / 10.97 | 42 | 45.35 | −13.94 |
| S-curve, Parallel | 10 µm | 4.94 / 5.10 | 36 | 51.41 | −13.69 |
| S-curve, Parallel | 5 µm | 9.22 / 9.99 | 50 | 73.97 | −13.76 |
| Bank, Waterline | 0.05 mm fixed | 6.54 / 6.56 | 37 | 260.61 | −1.08 |
| Bank, Waterline | 10 µm | 4.83 / 4.83 | 43 | 302.69 | −0.06 |
| Bank, Waterline | 5 µm | 2.44 / 2.45 | 60 | 433.95 | −0.05 |
| Cap, Waterline | 0.065 mm fixed | 13.36 / 21.08 | 46 | 266.53 | −31.32 |
| Cap, Waterline | 10 µm | 4.43 / 5.95 | 36 | 194.58 | −32.60 |
| Cap, Waterline | 5 µm | 2.12 / 8.26 | 52 | 301.49 | −33.12 |

All nine programs released. The 5 µm target exceeded its request on both the S-curve and cap. These are converged sampled peaks at (−4.275, −3.5961) and (5.37034, 0) mm respectively. The cap's peak lies on an interior meridian. Original planned-path sample maxima were 9.62 µm on the S-curve and 3.19 µm on the cap. The nominal imported mesh deflections were 14.56 and 40 µm. Across the three S-curve runs, about 32–34 mm² of core was more than 1 µm below CAD. Cap rim area more than 50 µm above CAD was 12.57, 28.13 and 20.47 mm² for fixed, 10 and 5 µm. The bank had no sampled core or edge area over 50 µm and fulfilled both sampled geometric targets at the tested import quality.


With a nominal 3 µm import, the same zero-allowance 5 µm Parallel request gave 2.44 / 2.50 µm p95 and maximum decoded crest in 51 passes and 77.49 modeled seconds. Worst core and edge form deviations were −2.55 and −4.14 µm. The corresponding coarse-import bracket spanned four consecutive cutting rows. Their individual contact heights varied enough to remove intervening valley witnesses even though the scheduled pitch was present. The tighter import preserved the requested shape detail in this trial.

## Access, orientation and mesh sensitivity

The initial matrix retained the calculated allowance on each job, with identical job settings between recipes. This is a separate comparison from the zero-allowance table.

- An authored 37° Parallel lay on the two-patch saddle held the sampled crest to 4.56 µm against 4.83 µm with 0.35 mm fixed pitch. The modeled time rose from 37.19 to 41.63 s.
- On the interrupted planar face, the 5 mm bore stayed open. The 10 µm Parallel target gave 4.96 µm against a 6.67 µm control at 0.4 mm spacing, with full sampled core and 88→102 passes. Waterline's flat-area raster on that same face gave 5.00 µm.
- At locked B4° C0°, Parallel on the S-curve released with the same 5.12 µm decoded crest as the vertical-axis job. The program decoded with the fixed index. Replay reported unchecked rotary corner blending. The indexed Waterline bank released, but the external ball evaluator could not cover a move whose equator was below the blank.
- The held-out oblique quadratic used the same 22° lay in both recipes. Fixed 0.32 mm spacing and the 10 µm request gave 4.28 and 4.85 µm, respectively, on measured crests. The target used 38 cuts and 43.60 modeled s compared with 40 cuts and 59.91 s. At the more conservative grid phase, the target swept 82.69 of 83.16 mm² of core below the blank top.
- The partly covered Parallel cap released with 50 omitted entries at fixed pitch and 9 at the target. Core area more than 50 µm above CAD fell from 250.14 to 9.65 mm², and edge excess persisted. Its 51.64 and 10.48 µm accepted crest maxima describe only brackets between reachable passes.
- Reimporting the same selected Waterline cap at nominal 8 µm deflection narrowed edge form error compared with nominal 40 µm. This trial retained the system's automatic allowance, which also changes with mesh resolution. On the tighter import, fixed versus target accepted maxima were 20.10 and 6.31 µm. Both had zero core area more than 50 µm above CAD. The 10 µm target spent 73 s planning instead of 20 s on the default import, and still left 17.57 mm² of rim more than 50 µm high.
- Both strategies refused a request of 0.1 µm and rejected straight and bull cutters with the target active. These cases produced no cut path. A separate whole-job 3 µm tolerance test refused to size the stock model on small coupons, which is why the operator comparison keeps stock tolerance unchanged.

## Contradictory witnesses

The first Waterline saddle result rose 19.43 µm across a 3.0525 mm axial span at (0.475, 1.98393) mm. A deliberate section perpendicular to its decoded owning chord gave a 4.67 µm crest across 0.3725 mm between distinct level chords and had no uncovered samples. The axial section crossed those contours obliquely. A broader independent set of 48 profiles perpendicular to the analytic level curves found a different 15.73 µm bracket near the saddle stationary region at (−0.2744, 0.3395) mm. Its p95 was 4.83 µm, and the two finer resolutions were within 0.12 µm on peak. The fixed-step control reached 28.42 µm in accepted analytic-gradient brackets. The 10 µm saddle job therefore has a real localized exception even after correcting the axial witness. The later paired sampler flagged the saddle, with 304 of 512 bracketed attempts and 105 runs without a transect. Its 132.38 µm maximum localized to the rim at (5.0, 4.03695) mm. The independent sampled positive CAD form peaked at 38.81 µm. At nominal 3 µm deflection, the independent analytic-gradient crest peaked at 4.87 µm, and the job used 73 passes and 646.44 modeled seconds. The original mesh used 67 and 607.09. The finer planned readout still peaked at an edge (3.10537, 5.0) mm with 50.49 µm, while all cutting runs received a transect. The scheduled height count increased from 45 to 48. Neither schedule included a flat-area level. The original mesh received 0.0149 mm automatic allowance and the finer import received 0.0032 mm, so this observation alone does not isolate the effect of mesh refinement.

On the S-curve with 0.0148 mm stock to leave, the original linked-path sampler's 12.132 µm crest matched 12.103 µm from decoded chords when both used the original mesh facets. The same decoded bracket against exact cubic normals measured 4.569 µm. The two valley facets stood 9.187 and 11.697 µm above CAD, while the peak facet stood 2.436 µm above CAD. At nominal 3 µm import deflection the 10 µm target kept 36 passes. The largest external CAD-relative crest changed from 5.123 to 4.921 µm, and the original linked-sample maximum went from 12.132 to 6.378 µm. Both programs released.


At the 5 µm Waterline cap witness, three consecutive decoded levels at Z12.2149, Z12.1539 and Z12.0911 mm all crossed the same interior meridian. The middle level's ball envelope stood 3.84 µm above the neighboring minimum around the witness. Its valley disappeared. Keeping those Z levels and restoring exact tangent sphere-orbit contacts gave a 1.91 µm local crest in the counterfactual. The observed coarse-import result was 8.26 µm. The spacing sequence already contained the required neighboring level. A separate run held the same 5 µm request and zero allowance while setting the whole-source import limit to 3 µm. Import finished in 143 ms. The run reached its 240 s bound inside planning, before returning a path or a capacity refusal. The bounded data do not establish the finer cap outcome.


## Revised Waterline scheduler and readout

The later facet-density bound re-ran the saddle with the same explicit 0.0149 mm allowance on both imports. At the default import the finest analytic-gradient peak fell from 15.73 to 8.39 µm as cut passes rose from 67 to 72 and modeled seconds from 607.09 to 656.18. Its middle profile resolution read 9.61 µm, with 2.60 mm of wide spans which separated into pairs at the finest step. The finest result bracketed 395.95 of 422.04 mm. At 3 µm import deflection, independently measured peak was 4.73 µm at the finest step and 4.72 µm at the preceding resolution. It bracketed 391.31 of 422.04 mm and used 77 passes and 675.84 modeled seconds. Both released and swept all sampled core below the blank top. Core excess maxima were 30.01 and 21.24 µm, respectively.

The new survey reports interior peaks separately from raw edge differences. The default and 3 µm imports gave interior app peaks of 7.82 and 6.17 µm. Raw edge differences were 128.56 and 94.63 µm. The survey reported 131 and zero cutting runs without a transect, respectively, and 231 and 314 unbracketed attempts. The edge differences are independent from the interior crest statement.

The 5 µm zero-allowance Waterline bank stayed at 2.45 µm external crest in 60 passes. The default-import 5 µm cap improved to 6.97 µm external crest in 55 passes and 313.42 modeled seconds. It still exceeds the request. The newer interior survey now flagged this case with a 22.49 µm sampled maximum and 202 cutting runs without a transect. The 55 passes count distinct pass IDs on linked Cut moves. The same toolpath contains 458 continuous cutting runs, which split at a changed pass, an intervening noncut role, or a tool-center gap over 1e−6 mm. The 512-attempt budget probes two sides of 256 starts. The remaining 202 runs describe missing survey coverage, independently of physical material removal.

The final zero-allowance 5 µm Waterline cap with a 3 µm whole-source limit released. The decoded meridians gave 2.06 µm p95 and 2.94 µm maximum. The two finest trace steps agreed to within 0.001 µm and bracketed 383.03 of 418.93 mm. The app measured 2.59 µm interior crest, with three unbracketed attempts and zero unsampled runs. It used 51 passes and took 283.57 modeled seconds. The rim still had 25.64 mm² more than 50 µm above CAD, a sampled high of 141.04 µm, and a core minimum of −2.53 µm. On this workstation the fine import took 145 ms, planning took 408.56 s, and replay took 67.03 s. Total time through release and the independent measurement was 483.45 s. This is a single cold-run latency with a 12-minute bound. See the [fine-mesh Waterline performance follow-up](waterline-performance.md) for the pinned reproduction and paired results.


## Measurement

The app samples interpass relief between located, linked cut passes against the imported drive mesh. It records the attempted and bracketed transects and counts cutting runs missed by the sampling budget. This planned-path statistic can differ from the result against the design, even when both samplers observe a physical crest. The nominal mesh deflection, planned-path relief, cut omissions and held or released program each describe a different part of the result.

The independent probe imports real STEP fixtures, runs the regular Engine through planning, verification and posting, and samples the decoded feed motion. Chord sweeps evaluate the exact lower envelope of a moving ball. For an indexed nose, the evaluator corrects the ball center for the decoded axis and requires its entire equator to clear the blank. It compares the envelope with the known analytic design without using the app's contact solver, mesh-distance results or dexel grid. It projects signed vertical error onto the CAD normal, which approximates the normal distance to first order. Local crest is the largest rise above linear interpolation between adjacent sampled valleys. Forms, edges, wide brackets and uncovered area are reported separately. The oracle excludes rapid moves and records replay findings separately.

The full-area runs use 0.14, 0.08 and 0.04 mm grids with two phases and the analytic surface-area Jacobian. The edge band is within 0.45 mm in projection of the outside trim or hole. Crest profiles refine 0.010, 0.005 and 0.0025 mm samples. Decoded maximum motion steps are 0.50, 0.25 and 0.125 mm, with chord tolerances of 1.0, 0.5 and 0.25 µm. The two finer peak estimates differed by 0.14 µm on the first target S-curve, 0.05 µm or less on the cap and 0.002 µm or less on the bank. Unbracketed spans remain outside the stated crest results. Controller blending, runout, material effects and physical acceptance are outside this experiment.

## Reproduce

Use a private checkout and the [workstation runner](../../integration.md#run-from-the-mac). The base was `b11de2a637e50e0215e68ab4b186ea70d65a4ea6`. The initial fixed-pitch source manifest was `24839a6706f1d1f4ded471489bad001231ebbd30cffeb12121bbdff9df9aadd7`. The initial combined feature manifest was `37fee0c62c7de3e30cccf8bee52e1d8602b8933ffdd525c60d647d8a231396c3`. The matched zero-allowance manifest was `415b574f10996bbcab02f20ce1cf8791a74dc7bd6e2f3b97a987f0bb7c03d3f0`. The paired-sampler replay manifest was `f9575372ef5f794e44a58f417de4aa0c67138bb037de65d679b3cf27112cd347`. The revised facet-density and interior/edge survey replay manifest was `04429ed042e41245e24a3fabb62ac463e2d347a48020772992ae179a3dc2209a`. The final cap and surface-library manifest was `bf3d0a913b68ec1df88f04ed6b6f314dc8e88ac9021ab53a1d10c2cd0959c20f`. The probe was run on that manifest and on the original saddle witness manifest `a9f990bb7b44cff92999b4a901bda82716b87445564663c2abbae1d7762af059`. The source matches those runs except for the chord helper's final blank line. The study includes the [independent probe](probe.rs) and its [ball-chord helper](chord.rs). The probe reuses the existing [envelope tree](../../../crates/chipwise/examples/saddle/envelope.rs) and [checked-in STEP fixtures](../../../cam/fixtures/coupons). The analytic equations are used only for measurement. Copy the documented probe files into the examples directory of a private checkout for an explicit run.

```sh
mkdir -p crates/chipwise/examples/geometric_scallop_probe
cp docs/research/geometric-scallop/probe.rs crates/chipwise/examples/geometric_scallop_probe.rs
cp docs/research/geometric-scallop/chord.rs crates/chipwise/examples/geometric_scallop_probe/chord.rs
python3 scripts/workstation.py \
  --add crates/chipwise/examples/geometric_scallop_probe.rs \
  --add crates/chipwise/examples/geometric_scallop_probe/chord.rs \
  -- env CHIPWISE_PROBE_MESH_LIMIT=default CHIPWISE_PROBE_ALLOWANCE=0 \
  CHIPWISE_PROBE_TARGET=0.005 cargo run --locked --profile quick \
  -p chipwise --example geometric_scallop_probe -- target waterline-bank
```

Use `manual` to reproduce fixed spacing, or `fine`, `flat` and `bull` for the refusal controls. The same cap test takes an import override of `CHIPWISE_PROBE_MESH_LIMIT=0.008`. Case selectors include `parallel-s-curve`, `parallel-indexed`, `parallel-rotated-saddle`, `parallel-bore`, `held-out`, `waterline-bank`, `waterline-cap`, and `waterline-rotated-saddle`. The last name identifies the saddle job. Its Waterline contours are determined by the vertical axis and saddle geometry.

The [earlier S-curve and saddle evidence](../2026-12-11-curvature-finishing.md) gives the analytic surfaces and the independent ball-envelope origin. The [surface portfolio](../portfolio/surfaces.md) has context for why an interpass height does not describe all remaining form or edge stock.
