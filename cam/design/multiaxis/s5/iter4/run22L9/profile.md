# Plan-time profile

The profile uses the frozen whole-sample tracker with Auto by width, posting mending and the cleared-side turn off, before the Bracket L3 correction. Both executions reproduced every prefix path, pass and lead tag, gap and posting link tag from all three unprofiled repeats.

| Scope | Best of three plan s | Profiled plan s | Sampled CPU s | Samples |
| --- | ---: | ---: | ---: | ---: |
| Bracket whole operation | 51.625 | 74.190 | 52.502 | 26,251 |
| Mold L11 | 38.153 | 67.058 | 43.182 | 21,591 |

Bracket used 17.2× its 3 s planning budget on the shared host. The brief's roughly 26 s and 15.6 s were earlier observations. The wall comparisons here use each scope's fastest release repeat with `RAYON_NUM_THREADS=4`. The spike planner reported one planning thread.

## Bracket whole operation

| Five leading named leaf costs | Samples | Share |
| --- | ---: | ---: |
| Residual-stock cell enumeration | 4,601 | 17.53% |
| Planar raster stock stamping | 4,398 | 16.75% |
| Planar stock occupancy lookups | 4,162 | 15.86% |
| Euclidean distance | 3,431 | 13.07% |
| Scalar floor and ceiling rounding | 2,343 | 8.93% |

All sampled instruction pointers resolved to a leaf symbol. 15.9% of samples also had a named caller in the captured chain.

## Mold L11

| Five leading named leaf costs | Samples | Share |
| --- | ---: | ---: |
| Planar raster stock stamping | 2,837 | 13.14% |
| Residual-stock cell enumeration | 2,621 | 12.14% |
| Planar stock occupancy lookups | 2,565 | 11.88% |
| Axial clearance and arrival geometry | 2,127 | 9.85% |
| Euclidean distance | 2,123 | 9.83% |

All sampled instruction pointers resolved to a leaf symbol. 9.5% of samples also had a named caller in the captured chain.

## Wall timers and repeated solves

| Scope | Poisson solves | Width selection and solves s | Section engagement replay s | Posting verification s |
| --- | ---: | ---: | ---: | ---: |
| Bracket whole operation | 27 | 0.753 | 15.857 | 2.141 |
| Mold L11 | 98 | 3.021 | 7.450 | 3.116 |

These are instrumented wall timers from the fastest unprofiled repeat, each with its own scope. The Poisson conjugate-gradient solve recurs at component attempts. It already warm-starts from the previous field values and rebuilds the local stencil. Incremental work could preserve untouched rows and update those at the moving clearance boundary. Component splits require new indexing, and a changed component extent changes the right-hand side. A reused solution would still have to meet the existing residual tolerance.

Width selection and iso-level bracketing also repeat around passes. They query paired wall and bank geometry and sample angular load. The in-process solve timer spans width selection plus the Poisson solve. The direct leaf samples expose individual kernels of that work. The counters give the timed phases because inlining and incomplete caller stacks limit phase attribution. Exact engagement and posting certification still depend on chronological swept stock.

## Sampling scope

Perf recorded one userspace task-clock sample per 2 ms of on-CPU time. The percentage denominator is every sample period in the scope. The exclusive table attributes by the sampled instruction pointer, grouping closely related functions such as the planar material and mask stamping routines. Input and output are included in the CPU windows. The call-chain table is a second view of the same denominator, with incomplete ancestry. Its buckets are partial phase attribution.

Mold executes L0–L10 before profiling the L11 window. That window begins at the received L10 completion and ends at the received L11 completion on the same monotonic clock as perf. Bracket includes all seven levels. Both captures used the frozen whole-run release executable.

To reproduce the sampling, build the release spike at `dc7c9a57` in the project Nix shell. Run it on the frozen dump and posted model with `S5_LEVEL_TRACK=1 S5_LEVEL_FAMILY=auto S5_LEVEL_BRIDGES=1 S5_TRACE_CUT_COVERAGE=1`. Record with `perf record -e task-clock:u -c 2000000 --clockid mono --call-graph dwarf,8192 --mmap-pages 128`. Timestamp the CLI's level-completion lines with CLOCK_MONOTONIC. Decode sampled instruction pointers with `perf script --ns -G -F comm,pid,tid,time,period,event,ip,sym,dso`.

[All exclusive cost groups](profile-costs.csv) · [Sampled leaf symbols](profile-leaf-symbols.csv)
