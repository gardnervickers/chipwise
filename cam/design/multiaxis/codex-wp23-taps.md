# WP-23b brief: tapped-hole recognition, tapping and thread milling

Read `codex-wp23.md` (whole file, including Status and Upstream gaps) first.
This package continues it on branch `wp23-taps`, based on `wp23-holes`.

## Goal

The bracket and manifold samples model their M5 and M8 threads at the pilot
(tap drill) diameter, with or without STEP thread or cosmetic-thread data.
Pass 1 refused to tap them and tapped separately modelled Ø6 bores instead.
Make the app recognise these as tapped holes, drill the tap drill, and tap
them to the thread, with thread milling as an alternative.

## Requirements

1. **Recognition.** `chipwise-part-insight` already has `HoleGroup.
   thread_guess` (`ThreadGuess`, `ThreadBasis::{TapDrillDiameter,
   NominalMajorDiameter, AuthoredThread}`). Check what it produces on the
   samples. Use, in order: authored STEP thread data (AP242 / cosmetic
   thread, thread attributes on faces or PMI, if the importer can reach
   them; report what the sample STEP files actually contain), then a pilot
   diameter that matches a standard metric coarse/fine (and UNC/UNF) tap
   drill within tolerance, then a nominal major diameter. Carry
   designation, pitch, major diameter, thread depth and confidence to the
   hole targets in `chipwise-cam`. Fix gaps in part-insight in its own
   files; keep the standard tap drill table in one place.
2. **Tapping the recognised holes.** The tapping adapter uses the thread's
   major envelope, not the modelled pilot wall, to decide what the tap may
   cut: a recognised tapped hole permits removal out to the major diameter
   along the thread depth (a finite thread envelope), so contact, stock
   commit and posted deviation measurement do not report gouge for the
   thread. Do this as the smallest shared mechanism (for example a per-hole
   permitted-removal cylinder in the selection or contact scene) and list it
   under shared-crate changes. Pitch comes from the thread; tool pitch must
   match or the op refuses with a typed error. Drill depth for the pilot
   covers the thread depth plus tap lead.
3. **Thread milling.** Add `thread_mill` as a strategy for recognised
   threads: helical interpolation at the thread pitch (internal, right
   hand default, climb), single-point or multi-form tool per the tool
   library's thread mill definition, radial passes per the operation, arc
   lead in and out, top-down or bottom-up. Helices go through the existing
   camcore helix passes and post as G2/G3 with Z. Register it in
   `NextRegistry::production()` for the existing `thread_mill` kind.
4. **Samples.** Change the sample default jobs so M5 and M8 holes are
   spotted, drilled to tap drill and tapped (or thread milled when the
   job selects it); drop the Ø6-bore tapping stand-in if it is no longer
   needed. End-to-end sample test as in WP-23: valid toolpath, posted
   G33.1/G84 (tap) or helical G2/G3 (thread mill), simulated hole at the
   major diameter over the thread depth within tolerance, zero gouge and
   collisions, cold plan time per operation under 1 s.
5. **Coupons and mutations.** Coupon with an M6 tap-drill hole: recognised
   as M6x1; tap and thread-mill paths. Mutations: wrong pitch (refused or
   caught by pitch check), thread mill helix not compensated for tool radius
   (diameter gate), thread envelope missing (gouge reported on tap).

## Process

As in `codex-wp23.md`: worktree here, branch `wp23-taps`, `robo-git
commit` in reviewable steps, `CARGO_BUILD_JOBS=8`, `CARGO_TARGET_DIR=$PWD/target`,
focused tests and `scripts/check.sh --fast` (another check may be running;
that is fine). Do not push. Append `## Status` and `## Upstream gaps`.
