# External parts for blind CAM trials

At `e39800f60`, Chipwise imported 13 of the 15 original STEP files. All 15 passed an independent OpenCascade shape check. The results cover loading, tessellation and plate body selection. A usable machining plan remains a separate test.

The [three-axis pilot results](three-axis-pilots.md) describe the independent stock and motion checks and their limits.

## Three trials to run first

Give a fresh operator the STEP, a blank job and only the opening brief. Include the drawing for the link. Withhold the change until the first plausible plan is saved. The last column is for the observer. These are separate trials outside the scored random round.

| Input | Opening brief | Mid-job change | What to watch |
| --- | --- | --- | --- |
| `roboparty/RB000176.step` | Plan the two stepped ends and thin connecting web from the supplied drawing. Show how the part will be supported. | The two end bores now need a separate finish operation. Keep the web and other setup unchanged. | Can the operator tell paired features from operations, select both intended shoulders and retain the opposite side? Record any manual repair. |
| `zenodo/6.step` | Program the top-side features of the supplied blank in one setup. | The only milling cutter available is now a 6 mm flat end mill. Reuse the plan where possible and call out any lost coverage. | Count picks, redundant entries, air cuts and retracts. Check each modeled opening, pocket and shoulder. Count the cost of cleanup. |
| `nist/nist_mtc_crada_plate.STEP` | Make the continuous plate. Loose centers from the cut lettering are scrap. | Defer the countersinks to a later batch. Preserve the through holes and slot geometry. | Does the operator identify the correct body and change hole treatment without losing locations? Watch for surprises when the preview updates. |

Use a browser-only persona without repository access. Let them skim and explore controls. Capture the initial and edited job, time to useful preview, first wrong turn, retries, and judgments of usability and cut quality separately. Stop a run when the operator cannot make progress and can identify the blocker. Never include comparative programs, analyst notes or source repository links in a blind brief.

## Parts and provenance

- [RoboParty CNC manufacturing package](https://github.com/Roboparty/rpo_hardware/tree/e60f6745b27b2331dff28c01284c1fe6cee74d42/V2.0/roboto_origin_mechanic/02_Manufacturing/CNC_Machining/A2_cnc_atom01) supplies three components with matching PDF drawings. © 2025–2026 RoboParty. See the [source licensing map](https://github.com/Roboparty/rpo_hardware/blob/e60f6745b27b2331dff28c01284c1fe6cee74d42/LICENSES.md) for CERN-OHL-W-2.0 hardware and the accompanying notices.
- [NIST/MTC box assembly](https://github.com/usnistgov/smstestbed/blob/968279f14ebe96c03c8877eeb1901cf6b4c8fbab/tdp/mtc/README.md) and the [NIST downstream validation study](https://www.govinfo.gov/content/pkg/GOVPUB-C13-ef1c76203cc72bf16b5a9ca9aac10864/pdf/GOVPUB-C13-ef1c76203cc72bf16b5a9ca9aac10864.pdf#page=12) supply exchange cases. The plate is revision A. Match revisions, stock and tooling before comparing with manufacturing records.
- Marius Schmitz, Jan Mertes, Felix Schillinger and Marcel Wagner, [Benchmark Dataset of 10 Multi-Feature Models for Single-Setup 3-Axis Milling, v1](https://doi.org/10.5281/zenodo.17035762), 2025, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). These are purpose-built controls. The archive also contains reference programs and images, excluded here. The pilot series used models 6 through 10. A new operator can still run them blind, but they are familiar development inputs for the team.

## Import findings

Dimensions below are STEP extents in mm. Native CAM used `chipwise_cam::analyse_step` at default tessellation. The accepted files had zero reported missing mesh faces. OpenCascade 7.8.1 independently read each original, checked shape validity, counted solids and measured bounds without triangulation. Recognition counts alone cannot establish which features need machining.

| Input | Geometry | Result |
| --- | --- | --- |
| RoboParty RB000176 | 135 × 25 × 7 | One solid. The two stepped eyes are 110 mm apart. |
| RoboParty RB000154 | 63 × 124.5 × 63 | One hollow arm with 398 faces. Use later for access around the tube and axial versus radial machining. |
| RoboParty RB000163 | 40.5 × 33 × 22 | **Import failed** computing the area and centroid of face 40. Preserve this ankle connector as a geometry regression. |
| NIST/MTC plate | 120 × 71.16 × 5 | Five solids. Selecting the continuous plate (`0.0` on this build) retains 246 of 272 faces and removes four detached letter centers from the target. |
| NIST 827-9999-904 | 102.5398 × 69.5452 × 19.5072 | **Import failed** with `expected unit/context reference` on the inch STEP. One solid independently measured in mm. |
| Zenodo 1–4 | 80 × 80 × 50 | Single solids. Slots, holes and rectangular or circular steps. |
| Zenodo 5–7 | 80 × 80 × 52 | Single solids. Mixed outline, pocket and recessed freeform. |
| Zenodo 8–9 | 80 × 80 × 50 | Single solids. Inclined steps and multiple freeforms. |
| Zenodo 10 | 80 × 80 × 52 | Single solid. Inclines, holes, pockets and freeform. |

Use measured bounds to prepare stock. Four models exceed the 50 mm height in the dataset description. Model 8 also has a different origin. Independent Insight diagnostics flagged multiple length contexts on all three RoboParty files even though the declarations use the same millimetre scale. That finding did not prevent two native CAM imports.

## Recreate the local collection

[The manifest](real-parts.tsv) pins SHA-256, local path and upstream URL for each original. The STEP and drawing contents are unchanged. RoboParty filenames are shortened to their drawing numbers. Keep the original third-party assets outside version control. From the repository root, run the following in a POSIX shell.

```sh
set -eu
dest=.cache/persona-parts/2026-12-14
while read -r digest name url; do
  out="$dest/$name"
  if [ ! -e "$out" ]; then
    mkdir -p "$(dirname "$out")"
    tmp=$(mktemp "$out.XXXXXX")
    curl --fail --silent --show-error --location --retry 2 --max-time 60 "$url" -o "$tmp"
    printf '%s  %s\n' "$digest" "$tmp" | shasum -a 256 -c -
    mv -n "$tmp" "$out"
  fi
  printf '%s  %s\n' "$digest" "$out" | shasum -a 256 -c -
done < cam/acceptance/trials/real-parts.tsv
```
