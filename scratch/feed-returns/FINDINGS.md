# Fed returns on the Mold: findings

Origin/main a45f172b. Default sample jobs as the workbench creates them
(`POST /api/jobs {"sample": ...}`), generic LinuxCNC mill (rapid 8000 mm/min,
max feed 5000 mm/min, tool change 8 s). Reproduce with `analyse.py`; the
per-op tables are in `summary.md`, raw numbers in `summary.json`.

## Timing used

* **app s / app linking / app ramps**: the workbench's own per-op figures
  (`presentation.rs` `operation_motion_summary`): the setup's lowered machine
  motion, each move's `achievable_duration_s()` under the machine profile's
  velocity and acceleration limits. "linking" = Lead + Link + Retract,
  "ramps" = Ramp + Plunge.
* **s at feed / s at rapid**: this script, length / programmed feed (or
  / 8000 mm/min rapid), no acceleration. Short link blocks make the real
  figure larger: Mold Rough stock links are 52 s by length/feed but 125 s in
  the app's accelerated figure.
* The roughing planner chooses between staying down and lifting with its own
  model (`s5-front/src/certification.rs` `exact_stop_block_seconds`): exact
  stop per block, 1000 mm/s² acceleration, rapid capped at 300 mm/s
  (18 m/min, 2.25× the machine's 8 m/min rapid).

## The fed returns are adaptive stay-down routes

The Mold roughing ops are climb-only, so every pass ends on the far side and
the tool has to come back. It comes back **at cutting feed along the floor**
(red in `mold-02-*.png`, `mold-05-*.png`), almost as long as the cut itself:

| Mold op | cut mm | fed link mm | runs | > 2D runs | app linking s | share of op |
|---|---|---|---|---|---|---|
| Rough stock (D12) | 9046 | 3652 | 158 | 45 | 125 | 21 % |
| Rough floor rest Z-11 (D8) | 3440 | 3280 | 128 | 46 | 102 | 33 % |
| Rough floor rest Z-13 (D6) | 2345 | 101 | 7 | 7 | 2 | 1 % |

Bracket Rough stock: 6.1 m fed links (71 returns > 2D, 76 s at feed);
Manifold Rough stock 4.4 m, Rough floor rest Z-23 4.4 m.

Source: `cam/spikes/s5-front/src/native/drive.rs` `arrivals()`. The polygon
flow proposes a floor route back to the next pass start; it is tried first
whenever its estimated time is **≤ `STAY_DOWN_BIAS` = 4.0 × the best lift**
(drive.rs:19, :183). Those moves are `MoveKind::Link` and
`native/prepared.rs:281` posts them at `cut_feed`. (The plan/link.rs
`connect_pass_proposed` path has its own bias of 1.5.)

`CHIPWISE_CAM_LINK_DEBUG=1 chipwise-cam plan mold.step` (log in
`data/mold-link-debug.log`): 224 floor routes offered, 207 within the 4×
bias, **48 of them slower than lifting by the planner's own estimate**,
together 74.6 s slower (159 were faster than lifting and are fine). Typical
case: floor 5.85 s vs retract 1.43 s, floor chosen.

This is not hold-down: it is the stay-down preference plus one-way passes.
Changing the rule is a design choice (stay-down avoids re-entry and air
rapids into stock; a lift costs re-entry risk); this note only measures it.

## Bigger time sink on the Mold: Cross finish entry helices

Not a fed return, but the largest fed non-cutting cost in the job:
**Cross finish surface** (parallel, bull 6 r1) is 3035 s of the Mold's
5082 s; **2623 s of it is "ramps"**. It makes 268 helical entries (one per
pass; climb-only so `full_retract_between_pieces`), each ~44 mm long
descending a mean 2.6 mm at a 3° helix, at the **plunge feed 276 mm/min**
(`next_surface.rs` sets `ramp: plunge`). Rapids are already two-stage down
to just above the incoming stock (#29), so the remaining 2.6 mm is the gap
between the incoming-stock estimate and the surface plus the allowance:
probably mostly air, not verified by simulation here. Entry order for
parallel: FromOutsideStock, RampAlongPass, then the default Helix
(`camcore/src/link/options.rs` default entry list); the outside profile has
not been milled yet, so interior pass starts are boxed in.

Mill outside profile (top): 438 s of 541 s is ramping at the 208 mm/min
plunge feed (9 ramps, 1.5 m). That ramp does cut, but at plunge feed.

## Top 3 Mold ops by fed non-cutting time

1. Cross finish surface: 2579 s of entry helices at plunge feed
   (≈ 2 600 s in the app). Not links, but fed and mostly above the surface.
2. Rough stock: 158 fed stay-down links, 3.65 m, 125 s app linking time
   (52 s by length/feed; 27 s if the same length ran at rapid; the 45
   returns > 2D have straight-line chords worth 16 s at rapid).
3. Rough floor rest Z-11: 128 fed links, 3.28 m, 102 s app linking time
   (42 s length/feed; 46 returns, chords 14 s at rapid).

Every native engine op also sets `link: feed` in `MoveFeeds`
(`crates/chipwise-cam/src/engine/*.rs`), but the finishing ops' fed links
are short (≤ 13 s each on the Mold).

## Not done

* No simulation check of which G1 moves remove no material; "fed travel"
  here means Link/Retract moves at a programmed feed, plus Ramp/Plunge
  entries reported separately.
* The separate "junk under cutting data and notes" remark was not looked at.
