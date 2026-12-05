# chipwise-adaptive-classic (Classic Adaptive)

A function-by-function Rust translation of FreeCAD's 2D adaptive clearing algorithm.

- Derived from FreeCAD `src/Mod/CAM/libarea/Adaptive.cpp` and `Adaptive.hpp` at commit
  `cbe00e709f1a0bd0e75b0dc466fff57084ab0092`.
- Copyright (c) 2018 Kresimir Tusek <kresimir.tusek@gmail.com>; translated to Rust for
  Chipwise.
- License: LGPL-2.1-or-later (see `LICENSE`). This crate is the only LGPL component in
  the Chipwise workspace; the rest of the repository is Apache-2.0. It depends on nothing
  in the workspace, only `clipper2-rust` (=1.2.0, with its `using_z` feature) and `std`.

The translation keeps upstream behaviour, constants, control flow and function names
(snake_cased), so it can be diffed against the C++:

| upstream | module |
|---|---|
| `Adaptive.hpp` types, `Adaptive2d` members and constants | `lib.rs` |
| file-scope helpers ("Utils - inline", "Utils"), Clipper1-compatible offset wrappers | `utils.rs` |
| `class ClearedArea` | `cleared_area.rs` |
| `class Interpolation` | `interpolation.rs` |
| `Adaptive2d::CalcCutArea` | `cut_area.rs` |
| `Adaptive2d::ApplyStockToLeave`, `Adaptive2d::Execute` | `execute.rs` |
| `FindEntryPoint`, `IsClearPath`, `IsAllowedToCutTrough`, `ResolveLinkPath`, `MakeLeadPath`, `FindLinkPath`, `AppendToolPath`, `CheckReportProgress`, `AddPathsToProgress` | `linking.rs` |
| `PathIntersectArea`, `ProcessPolyNode` and its lambdas | `process.rs` |
| libstdc++ `std::sort` (tie order) | `cpp_sort.rs` |

`src/bin/adaptive-classic-drv.rs` is a command-line driver (text rings in, JSON out) used
to check the translation against a C++ build of the pinned upstream files.

## Deliberate deviations

Only debugging and console code is left out; none of it affects the output.

- `DEV_MODE`, `DEBUG_SVG` and `PerfCounter` code is not translated (`DebugSVGInfo`,
  `writePreprocessingSVG`, the perf counters and the DEV_MODE statistics). As upstream
  without `DEV_MODE`, `UnexpectedRotateIterations` is therefore never set.
- Messages upstream writes to `std::cout`/`std::cerr` are not printed (each is marked by
  a comment where it was).
- The progress callback is a `&mut dyn FnMut(&TPaths) -> bool` instead of
  `std::function<bool(TPaths)>`; returning true still stops processing. Progress timing
  still uses the C `clock()` interval, as upstream.

Notes on equivalences that are not one-line-for-one-line:

- The lambdas of `ProcessPolyNode` capture its locals by reference; here those locals sit
  in a `PolyNode` struct and each lambda is a method taking it.
- Upstream uses `std::sort` with comparators that leave ties; `std::sort` is not stable,
  so `cpp_sort` reproduces libstdc++'s introsort to keep the same tie order.
- C++ implicit conversions are spelled out: `long(x)` truncates (`as i64`),
  `Point64(double, double)` rounds half away from zero (Clipper2's constructor),
  `std::min`/`std::max` on doubles keep their argument-order semantics (`cmin`/`cmax`).
- Upstream leaves `ReturnMotionType` and `ClearedArea` uninitialised for a region whose
  start point is not found; here they are 0.
- As upstream, `ResolveLinkPath` gives up after a CPU-time budget
  (`max(keepToolDownDistRatio, 3) / 6` seconds of `clock()`), so on very slow machines
  link resolution can differ between runs.
