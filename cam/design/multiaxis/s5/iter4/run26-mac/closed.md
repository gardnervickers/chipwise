# S5 run 26 · closed wavefront regions

Run 26 starts at `52f45b14`. The merge from run 25 adds documentation and receipts. Production crates, manifests, posts, acceptance inputs and the run 15d models match `4605c8c2`. The cached release camcheck is `chipwise_cam-fb661380b5ec815f`, SHA-256 `c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3`.

## Mold omission attribution

| Source | L11 omitted cuts | L12 omitted cuts | Omitted entries | First destination L11 / L12, mm |
| --- | ---: | ---: | ---: | --- |
| Box alone, `4e553793` | 60 | 13 | 0 | (50.670, 68.667) / (7.154, 33.819) |
| Run 24 alone, `26bdd35c` | 49 | 13 | 0 | (50.670, 68.667) / (7.154, 33.819) |
| Run 25, `9765f483` source | 57 | 13 | 0 | (50.670, 68.667) / (7.154, 33.819) |

Both standalone sides already fail at the same first destinations with `no_certified_arrival`. The production replay of their shared base checks where those refusals first appeared.

## Mold thin refinements before changes

Horizontal area is the reduction in the independent R/64 reachable residue between the kernel entry-only prefix and the complete kernel path. Pass count is the evaluator's kernel count. Each sample section has one closed legal centre ring, and the wavefront planner reused the single source entry at each level.

| Level | Kernel horizontal area, mm² | Kernel passes / horizontal length, mm | Kernel centre bounds X / Y, mm | Wavefront result |
| --- | ---: | --- | --- | --- |
| L7 | 28.670 | 59 / 47.368 | 78.584–85.402 / 48.596–55.402 | 101 legal lattice sites, 32 active in eight components. The Poisson trials produced no legal contour. No floor cut. |
| L10 | 6.829 | 57 / 20.901 | 80.838–83.117 / 50.825–53.171 | 9 legal lattice sites, zero active. The wall trial refused engagement above the normal ceiling (50.130°). No floor cut. |
| L14 | 1.784 | 40 / 68.856 | 79.993–94.007 / 19.910–20.089 | Zero active components. The wall trial hit the centre-domain or protected-stock chord limit. No floor cut. |
