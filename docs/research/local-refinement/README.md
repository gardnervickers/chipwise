# Recovering a narrow web from retained machining history

Research on `e39800f60`, 14 December 2026. [Native probe at 368c3d6c7](https://github.com/gardnervickers/chipwise/blob/368c3d6c7d828f1cb95fe006b45daca187b70f60/crates/chipwise-dexel/examples/local_refinement/main.rs) · [Runner](run.py) · [96 process measurements](data.csv)

**Pursue a separate inspection section for single-setup box stock.** Two vertical passes left a 30 µm web. Chipwise’s default 200 µm XY stock grid showed an empty section. Replaying the original motions through a small box at 7.8125 µm recovered the web across all 256 rows. On a 20 µm diagonal with an edge cut, a fresh local replay plus section took 3.63 ms versus 58.30 ms for a fresh whole fine replay. Both showed the same 360 erroneous pixels against analytic geometry. Matching the fine replay tells us what Chipwise would show at that resolution. It does **not** establish dimensional accuracy.

## What the experiment reconstructs

Start from an analytic 4 × 4 × 0.5 mm box centred in XY, top at Z = 0. Keep the assembled tools and ordered part-frame `PoseMove` history in memory. Intersect the blank with the requested XY area, keeping its full thickness. Run [sweep_input](../../../crates/chipwise-dexel/src/stock.rs) directly on that pristine box and use [plane_section](../../../crates/chipwise-dexel/src/stock/query.rs) at Z = −0.125 mm. Every route samples the same 0.5 × 0.5 mm square at 256 × 256 pixel centres. Pixel spacing is 1.953125 µm. Increasing that raster alone cannot add native rays. The probe never reads a coarse snapshot to seed a finer one.

For the idealized cuts in this experiment, intersecting with the window before subtracting each swept solid gives the restriction of the same physical set. This assumes an exact blank, unchanged trajectory and tool, and removal independent of material elsewhere. For first-remover and time attribution it also requires motion order and the original clocks. The set identity alone says nothing about where two discrete grids place their rays.

Eight shallow remote passes use a 0.125 mm flat tool at Z = −0.0625 mm. The two web passes use a 1 mm flat tool at Z = −0.1875 mm. Their centre lines extend beyond both ends of the window, at signed distances ±(0.5 mm + half the web width) from its midline. At section depth the analytic test is `abs(n · xy − offset) < width / 2`. The unit normal is (1, 0) or (0.8, −0.6). The edge edit adds a 0.125 mm tool pass at Y = 0.28125 mm. Its centreline misses the crop and its swept disc cuts 31.25 µm into it. The reference excludes the entire band within 0.0625 mm of that line. This is an analytic section of prescribed sweeps. There are no simulated links or machine setup claims.

| Web | Ideal occupied pixels | Coarse missed / extra | Aligned missed / extra | Coarse / aligned rows with stock |
|---|---:|---:|---:|---:|
| 30 µm straight | 4,096 | 4,096 / 0 | 0 / 0 | 0 / 256 |
| Same web shifted 100 µm | 3,840 | 0 / 22,272 | 0 / 256 | 256 / 256 |
| 20 µm diagonal | 3,328 | 3,272 / 386 | 256 / 128 | 34 / 256 |
| 50 µm diagonal | 8,192 | 4,292 / 8,648 | 278 / 266 | 204 / 256 |
| 20 µm diagonal after edge edit | 3,120 | 3,064 / 386 | 240 / 120 | 34 / 240 |

Each aligned section above matched the full fine mask at every pixel. The two diagonal histories before and after the edit produced identical coarse masks. The fine edit cleared exactly the last 16 rows. Replaying after undo restored the original mask. A separate test found the original 30 µm interval on a **coarse X ray** even when the majority occupancy view showed no web. For an isolated axial measurement, the existing interval query can already be useful.

## Work and latency

The native compiler examines all poses and rejects translated layers outside the replay box using their swept bounds. The aligned version rounds the requested bounds outward on the original blank’s fine lattice and adds one guard cell on each XY side. The raw version clips exactly at the window. The optional selected version scans the full history once before compiling. It retains motions whose XY endpoint box, expanded by the maximum radius of the whole assembly plus one requested pitch, overlaps the aligned box. This bound is specific to valid straight translations with fixed +Z axes. Selection preserves lines and timestamps but renumbers moves and can change the last time. Use it only for the final plane here.

Medians of four fresh processes per row on the local Apple silicon Mac, two Rayon threads, Nix Rust 1.98.1, quick profile. Pass order reverses each round. The 259-move case uses 32 segments per remote pass. Longer histories split only those remote moves. Every local result for the longer histories was compared with the 259-move whole fine reference. The section geometry is independent of those shallow passes. Whole fine cost was measured only on the short history.

| Route | Input → compiled moves | Retained layer sweeps | Rays | Replay ms | Through raster ms | Peak RSS MiB |
|---|---:|---:|---:|---:|---:|---:|
| Whole coarse | 259 → 259 | 259 | 520 | 0.31 | 3.32 | 3.28 |
| Whole fine | 259 → 259 | 259 | 327,680 | 55.48 | 58.30 | 48.30 |
| Raw | 259 → 259 | 3 | 12,288 | 0.75 | 3.61 | 4.52 |
| Aligned | 259 → 259 | 3 | 12,804 | 0.79 | 3.63 | 4.64 |
| Selected | 259 → 3 | 3 | 12,804 | 0.75 | 3.56 | 4.55 |
| Aligned | 4,099 → 4,099 | 3 | 12,804 | 1.96 | 4.81 | 6.68 |
| Selected | 4,099 → 3 | 3 | 12,804 | 0.84 | 3.81 | 5.33 |
| Aligned | 65,539 → 65,539 | 3 | 12,804 | 16.96 | 19.85 | 45.69 |
| Selected | 65,539 → 3 | 3 | 12,804 | 1.36 | 4.24 | 23.58 |

The replay timer starts with the retained input available and includes crop construction, all selection and copying, compilation, grid initialization and ray cutting. The second timer ends after section sampling. Process launch, generating the input, checking the result, serialization and teardown are outside both. RSS from `wait4` includes the entire child, retained inputs and output. Separate processes exclude any live host or original coarse stock. Whole fine ranged from 39.77 to 60.26 ms through raster. The aligned short case ranged from 3.48 to 3.91 ms. The selected and aligned masks agreed for all 24 pairs. The long case deliberately has few relevant moves. Dense local cutting, deep stock and concurrent requests could cost much more. These results justify measuring a linear screen before building an index.

## Why a separate view matters

- Panning by half a fine cell in X changed 600 raw pixels relative to whole fine. Panning by (+13, −2) µm changed 613. Alignment eliminated both differences. At the latter pan the test compared every local ray’s clipped intervals and original first-remover index, line and operation against full fine, plus four time sections across the last three strokes. All matched. Only the unfiltered route was tested for attribution.
- Placing samples on cell boundaries by shifting both axes by 1/1024 mm exposed a limit. At requested pitches 7.8125, 9, 10, 12, 13 and 20 µm, aligned differences were respectively 0, 0, 0, 12, 12 and 140 pixels. Grid pitch is refitted from each box’s extent and rounded cell count. Even one rounding difference can change the selected column at a tie. Using the whole grid’s indices on local rays reduced the last three counts to 0, 0 and 101. Each remaining discrepancy had a projected witness on a web wall within 1e−12 mm. That association does not prove a single numerical cause.
- A guard cell separates the displayed section from artificial crop faces. These tests establish no general halo size or seamless mesh join. Keep a visible inspection boundary, report actual pitch and the source revision and time. Suppress artificial caps. An exact shared grid would need common integer indexing **and** identical world-coordinate evaluation, plus tests of cutter tangencies. Avoid presenting width, absence, completeness or clearance as proven from this raster.

## Workbench follow-up

The [local inspector](../../kernel.md#local-stock-inspection) replays planned machine motion. The probe above used pose moves. The inspector uses a distinct move-index clock and the same machine kinematics, tool bindings and stock removal primitives as the planned playback. It constructs a thin, blank-aligned slab in XY, XZ or YZ. All earlier moves and the active move participate, including rapids and cutters with their centers outside the window. Later moves cannot precede the active move’s first contact. No coarse stock seeds the fine replay.

The [replay tests](../../../crates/chipwise/src/replay/inspection/tests.rs) recover the thin web, compare against a whole fine blank including a partial sweep and a curved cut, and cover cancellation, the edge of the blank, and work limits. The [HTTP test](../../../crates/chipwise-cam-server/tests/api/stock.rs) changes playback time while keeping job accuracy fixed. The [browser test](../../../cam/workbench/tests/browser/stock-section.browser.mjs) delays a response during a plane change and checks that no stale section survives.

On a bracket with a 6 mm flat cutter and 1,431 planned moves, an independent check intersected the swept disks of all prior linear cuts and the current partial cut with a horizontal plane. Three positions along a shoulder, three window widths and three times gave 27 queries. At mid-stroke in a 0.8 mm square, 250 of 65,536 samples differed at the curved edge on a 12.5 µm grid. At ±0.02 move fraction the masks agreed everywhere on that square. The largest discrepancy in this set was 512 samples in a 1.6 mm square. The median query took 62 ms including the local SSH connection to the NixOS test host and decoding, excluding the workbench’s 100 ms input delay. This is one warm playback on a shared host.

These sections are for visual inspection. The target is tessellated and ambiguous crossings are shown separately. The implementation supports original setup-aligned boxes, round bars and chains of aligned remounts. A second comparison replays the thin web from the side and then flips the blank. The local and whole fine grids agree at each tested clock, including mid-stroke. For round bars the [native sweep](../../../crates/chipwise-dexel/src/stock.rs) clips each cylinder ray to the local grid. Tests compare a stroke crossing the rim against a whole fine replay and check a tilted bar after translation against its axial and radial limits away from the sampled boundary. Another test inspects a 0.1 mm window on a 24 mm diameter bar whose full fine grid exceeds the simulator budget. The implementation declines oblique remounts, tilted boxes, mesh blanks and incomplete playback histories. A display request has no effect on planning, findings or release.

Plakhotnik et al. describe local detail on demand and illustrate scallops via shader rendering in [Framework for Coupled Digital Twins in Digital Machining, Fig. 8](https://www.mmscience.eu/journal/issues/november-2021/articles/framework-for-coupled-digital-twins-in-digital-machining/download#page=4). Autodesk documents the [stock accuracy and regeneration tradeoff](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDB27B568A-3BBF-48A6-B430-BBA619B906D0.htm) and [separate animation and verification roles](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUID76F8D8EF-2725-4203-944B-B9345936DDDB.htm). These are context for the inspection question. All numbers above come from the Chipwise probe.

## Reproduce

The experimental Cargo driver is archived at `368c3d6c7`. Use that checkout
for these commands. Its output is research evidence, independent of the live planner.

From the repository root with the project flake enabled, on macOS or Linux with Python 3.10 or later.

```sh
export CARGO_TARGET_DIR="$(mktemp -d)"
export RAYON_NUM_THREADS=2
direnv exec . cargo test --locked --profile quick -j 2 -p chipwise-dexel --example local_refinement -- --test-threads=1 --nocapture
direnv exec . cargo build --locked --profile quick -j 2 -p chipwise-dexel --example local_refinement
probe="$CARGO_TARGET_DIR/quick/examples/local_refinement"
direnv exec . python3 docs/research/local-refinement/run.py "$probe" > "$CARGO_TARGET_DIR/results.csv"
"$probe" nick aligned 0.013 -0.002 0.0078125 32
```

Positional arguments are case, mode, centre X and Y offsets in mm, fine pitch in mm and segments per remote pass. See [run.py](run.py) for the matrix. The binary prints JSON including a hexadecimal mask, X fastest with the first pixel in the high bit. The CSV keeps its SHA-256 digest, false negatives (`missed`), false positives (`extra`) and differing bits against the fresh fine mask (`vs_fine`). The `pitch` column identifies the comparison group. Actual XY pitches are separate columns. Only the centred nick and its longer histories have timing repeats.
