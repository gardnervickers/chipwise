# GPU radial contact spike

The mold planner made **zero radial cull calls** at one and eight Rayon
workers. `Locator::locate_grid` is the only caller of this extension point.
Moving its cull to a GPU offers no speedup for the measured planner workload.
The spike uses the existing locator interface and leaves the planner
untouched. GPU-injected plan byte comparison was not run.

## Use and exactness

Enable the crate's `gpu` feature, then pass `&GpuCull` to
`Locator::with_candidate_culler`. `GpuCull::try_new(min_pairs)` reports
initialization errors. `try_new_or_simd(min_pairs)` keeps SIMD available if
device setup fails. Both use SIMD for packets smaller than the chosen
threshold, and for busy slots, unavailable devices, resource failures and
readback errors or timeouts. Three submission slots share one pipeline and
each retain their own buffers. Instrumentation is enabled with the spike and
counts packets, pairs, matches, fallbacks and accumulated worker times.

Plan bytes depend on keeping every pair the CPU f64 test would keep, returning
pairs in ascending (query, candidate) order, and rerunning the original f64
test in `GridBounds::filter`. The host encloses centers and rounds bounds
outward in coordinates relative to a packet origin. It encodes values outside the
proven range as unconditional keeps. The [shader](src/radial.wgsl)
documents the f32 arithmetic bound covered by upward-rounded squared reach.
Each dispatch starts with a cleared reject bitmap and writes a nonce in its
trailing word. The host falls back to SIMD if the readback nonce differs
from the submitted nonce. It decodes the bitmap in index order and the exact
solver receives the same inputs and tie-break order.

Provisional culling can differ in these places.

- Near the radial limit, coordinate enclosures and the rounding margin can
  keep extra pairs.
- Tiny and non-finite values or values beyond the proven arithmetic range
  can keep extra pairs.
- Device matches carry a placeholder distance. The locator recomputes each
  distance in f64 and removes the extra pairs before solving contacts.

Metal device tests ran on an Apple M4 Max and passed, including the
adversarial packets and locator bit equality on mold, bracket and manifold
at one and eight workers. The manifest also enables Vulkan.

The arithmetic bound assumes WGSL accuracy for add, subtract and multiply.
A driver that compiles with looser math could break it. Metal uses the
compiler's default math mode in wgpu.

## Measurements

Apple M4 Max, Metal, `ci` profile, medians of three alternating trials.
Everything below is one Mac. Vulkan on Linux has **not been run**.

**Planning.** The planner never calls this hook (`locate_grid` has no caller
outside `chipwise-contact`), so the GPU changes no plan and saves no
planning time on any part. The plan-level byte comparison was not run.

**Where one-thread cold planning goes** (1 ms sampling over 25 s, self time
charged to the innermost Chipwise module). Any of these would need its own
GPU kernel.

| Part | Clearance | Locate | Stock sim/sweep | Geometry | Other |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mold | 29% | 22% | 27% | 17% | 5% |
| Bracket | 20% | 0% | 46% | 13% | 21% |
| Manifold | 1% | 0% | 86% | 4% | 9% |

**Locator grid, 0.24 mm, warm device** (wall ms; GPU bits equal to scalar).

| Part | Threads | Scalar | SIMD | GPU, all packets | GPU, packets >= 8,192 pairs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mold | 1 | 376.8 | 386.0 | 4325 | 404.2 |
| Mold | 8 | 51.5 | 51.8 | 100.7 | 56.2 |
| Bracket | 1 | 347.0 | 350.8 | 4765 | 363.9 |
| Bracket | 8 | 47.0 | 46.5 | 90.2 | 50.3 |
| Manifold | 1 | 182.2 | 186.2 | 3656 | 192.9 |
| Manifold | 8 | 24.1 | 24.6 | 48.2 | 27.5 |

Thresholds of 8,192 and up mostly measure the wrapper around SIMD, since
almost no packet is that large. At eight threads, packets that find all
slots busy also use SIMD. Radial culling is only 4 to 11% of one-thread grid
time, which caps any gain here.

**Flat packet against every triangle, including transfer and recheck** (ms).

| Part | Pairs | SIMD, 1 thread | GPU |
| --- | ---: | ---: | ---: |
| Mold | 70,872 | 0.050 | 0.416 |
| Mold | 1,133,952 | 0.798 | 0.636 |
| Mold | 24,450,840 | 17.308 | 5.635 |
| Bracket | 1,025,024 | 0.734 | 0.524 |
| Bracket | 5,985,980 | 4.316 | 2.048 |
| Manifold | 1,081,344 | 0.790 | 0.505 |
| Manifold | 4,762,560 | 3.399 | 1.759 |

The first tested size where the GPU won was about 1 million pairs. The
largest packet the grid makes is 8,384 pairs. The best ratio against one
SIMD thread was 3.1x, so eight threads would match or beat it.

**Conclusion.** This hook is the wrong target: the planner does not use it,
its packets are too small and it is a small share of the work. A GPU is
only interesting for Mold locate or clearance, or stock simulation, batched
into packets of a million or more tests. That is a different design.

## Run

```sh
cargo --offline test --locked -p chipwise-contact-gpu --features gpu -- --nocapture
cargo --offline test --locked --profile ci -p chipwise-cam --lib --features contact-gpu-spike contact_gpu:: -- --include-ignored --skip planner_profile_loop --nocapture --test-threads=1
CHIPWISE_PROFILE_PART=mold CHIPWISE_PROFILE_SECONDS=20 cargo --offline test --locked --profile ci -p chipwise-cam --lib --features contact-gpu-spike planner_profile_loop -- --ignored --nocapture
```

Both timing tests cover mold, bracket and manifold. The locator times warm
devices at 0, 1,024, 8,192, 65,536 and 1,048,576 pairs. Set
`CHIPWISE_CONTACT_GPU_MIN_PAIRS` to select the flat crossover threshold,
which defaults to zero. The equivalence tests always request zero.

The planner loop defaults to mold and 20 seconds. It prints `profile start`
after STEP and job setup, then finishes the last cold plan even if the
requested duration has elapsed. Application and workspace defaults keep the
feature off.
