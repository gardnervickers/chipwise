# S5 run 19b · remaining levels

All 28 levels outside the three headline comparisons were attempted. Reachable areas use the independent evaluator on the frozen section. “Returned with gap” includes a rejected field component or a reachable planner patch. The fine evaluator can independently measure zero residue after a coarse component rejection.

## Mold

The whole schedule returned all 18 level artifacts. Floor status comes from production `s5_after_camcheck`.

| Level | Wavefront outcome | Kernel mm² | Wavefront mm² | First traced stop or reported patch reason |
| --- | --- | ---: | ---: | --- |
| L0 | Returned with gap | 0.000 | 104.660 | material intercepted on the left |
| L1 | Returned with gap | 0.000 | 118.696 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L2 | Returned with gap | 0.000 | 95.827 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L3 | Returned with gap | 47.294 | 284.906 | engagement above normal ceiling |
| L4 | Returned, floor missing | 0.000 | 90.800 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L5 | Returned, floor missing | 0.000 | 58.438 | material intercepted on the left |
| L6 | Returned with gap | 0.000 | 0.000 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L7 | Returned, floor missing | 0.000 | 28.670 | engagement above normal ceiling |
| L8 | Returned, floor missing | 0.000 | 21.366 | the checked passes did not sweep this reachable stock |
| L9 | Returned, floor missing | 0.009 | 14.317 | the checked passes did not sweep this reachable stock |
| L10 | Returned, floor missing | 0.009 | 6.838 | the checked passes did not sweep this reachable stock |
| L12 | Returned with gap | 122.625 | 609.179 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L13 | Returned with gap | 5.335 | 111.604 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L14 | Returned, floor missing | 3.322 | 5.106 | the checked passes did not sweep this reachable stock |
| L15 | Returned, entry only | 0.791 | 0.791 | the checked passes did not sweep this reachable stock |
| L16 | Empty section | 0.000 | 0.000 | — |
| L17 | Returned with gap | 0.000 | 36.141 | the checked passes did not sweep this reachable stock |

## Manifold

L0–L4 use the whole-schedule prefix emitted before L5 stalled. L6–L11 use isolated input levels with the same planner configuration and posted model. These isolated paths have independent section metrics. There is no whole-schedule wavefront replay.

| Level | Wavefront outcome | Kernel mm² | Wavefront mm² | First traced stop or reported patch reason |
| --- | --- | ---: | ---: | --- |
| L0 | Returned with gap | 40.289 | 465.144 | active component has no cleared centre at its boundary |
| L1 | Returned with gap | 2.549 | 113.106 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L2 | Returned with gap | 184.535 | 1588.386 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L3 | Returned with gap | 190.696 | 1588.482 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L4 | Returned with gap | 22.931 | 48.182 | the checked passes did not sweep this reachable stock |
| L6 | Watchdog stop | 188.288 | — | Repeated certified right-edge trial, 72.984 mm at 7.0° and isovalue 0.32696014 |
| L7 | Returned with gap | 170.367 | 1383.478 | closed front has no certified full lap with cleared leads |
| L8 | Returned with gap | 0.000 | 144.958 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L9 | Returned with gap | 0.000 | 177.205 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L10 | Returned with gap | 0.000 | 177.205 | short front exceeds the exact wall allowance and cannot continue the previous pass |
| L11 | Returned with gap | 0.000 | 177.205 | short front exceeds the exact wall allowance and cannot continue the previous pass |

[Focus diagnoses](focus.md) · [Reproducers](reproducers.md)
