# Motion-time link choice on NixOS

Merge `bac3c209` has first parent `686c78cc` and second parent `d77638bb`. I compared the two local release builds with the wavefront strategy on the 37 production sample section dumps. The link chooser ran only in the merged flag-on arm. Each arm used the same section inputs, posting model and tool feed.

The flag-off test compares the literal JSON bytes of the ordered `after_path` arrays from the pre-merge and merged builds. The flag-on test compares every ordered source cut's start, endpoint and move kind with the merged flag-off control. The independent replay compares the exact cut, lateral-cut, entry, engaged-cut, low-load and wall-contour length values and the occupied reachable-stock intervals in each section lattice. Mold L16 has an empty legal-centre scope. [Level checks and path hashes](link-levels.csv)

The production test independently decodes the pinned NC and matches each nondegenerate source cut, including certified removal-free fed aliases when present. Strict posted coverage requires no missing source or decoded moves and zeros for engaged links, wrong-direction cutting, rapid collisions, entry violations, omitted cuts and omitted entries. The operation clock sums the posted exact-stop fed-link and rapid times. It uses one deterministic posted schedule per arm. [Operation checks](link-operations.csv)

The lift comparison uses the posted source tags. A group contains consecutive lift-tagged source ranges between cuts or native entries. It counts as a minimum lift if it rises without reaching the full operation clearance from the flag-off source plan. The operation ledger also records all scheduled lifts, replay lifts and posted retract groups. [Archived comparison and minimum-lift convention](../run38c-mac/closed.md)

| Sample | Exact-stop non-cutting s, off → on | Kernel s | Camcheck, off → on | Strict posted levels, off → on | Below-clearance lifts, off → on |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket | 142.310 → 124.183 | 622.367 | 0 → 0 | 7/7 → 7/7 | 129 → 95 |
| Mold | 252.390 → 206.380 | 537.110 | 0 → 0 | 18/18 → 18/18 | 312 → 136 |
| Manifold | 889.246 → 495.822 | 844.841 | 101 → 0 | 12/12 → 12/12 | 1237 → 157 |

- Ordered flag-off path bytes match on 37/37 levels.
- Flag-off inter-level transfer bytes match on 37/37 levels.
- Ordered source cuts with the flag on match on 37/37 levels.
- Ordered native entries with the flag on match on 37/37 levels.
- Independent replay length values match on 37/37 levels.
- Occupied reachable-stock intervals match on 37/37 levels.
- All six gate values are zero on all 37 levels in both modes.

The native post accounts for all 147,876 nondegenerate source cuts in each mode. Manifold flag-off exits 101 on the kernel non-cutting time gate, with 889.246 s against 844.841 s. Enabling the link chooser clears that gate and all three operations exit 0.

Bracket reproduces the archived exact-stop non-cutting times to the millisecond. Mold's NixOS times are 1.853 s lower off and 0.029 s lower on. Manifold's times are 6.169 s lower off and 2.782 s lower on. The NixOS Manifold receipt covers 40,213 source cuts. The archived Mac run mapped 41,146 and reported 1,253 → 167 minimum lifts using its decoded connector groups. The local source-tagged lift grouping and separate scheduled counts are recorded in the operation ledger. [Archived production and timing results](../run38c-mac/closed.md)
