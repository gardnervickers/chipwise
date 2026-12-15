# Local preparation of sharp cutter-center turns

On the shallow pocket in [manifold.step](../../cam/samples/manifold.step),
a 6 mm flat end mill fits the R3 corner with essentially no turning radius
left for the cutter center. It approaches both walls at once. Improving the
roughing residual on the diagonal alone barely changed the contact angle.

| Shallow pocket only | Peak sampled flank contact | XY cutting distance per level | Estimated time |
| --- | ---: | ---: | ---: |
| Direct, revision 7e89d5dfd | 116.8° | 63.8 mm | 38.2 s |
| Two radial passes, 0.15 mm stepover | 109.5° | 126.4 mm | 74.2 s |
| Local tangent loop | 93.5° | 72.8 mm | 43.6 s |

All three cut to Z−15.95 mm in five levels. Each loop starts on the
incoming straight, touches the outgoing line, and returns to its starting
point and heading. The tool then cuts the original corner. For a heading
change θ, a tangent circle of radius r retreats r (sec(θ/2) − 1) from
the apex along its bisector. The trial splits the programmed radial skin
in half there. For 0.30 mm stock and a 90° turn, r is about 0.362 mm.

The planner tries this when smaller radial steps still leave a measured
flank excess. It keeps the warning and checks the whole path again.
The loop is optional. A refused or incomplete trial falls back to the
ordinary contour. The rule applies to sharp line junctions with enough
land on both sides. It excludes wear compensation, alternating direction,
overlap and multiple radial laps at a level.

## Experiment

Use the XYZ setup with 1 mm stock above and below the sample, no lateral
stock, and 0.1 mm finish tolerance. Face with fm25. Rough with Adaptive
Wavefront, em6, 6 mm stepdown, 0.9 mm stepover, reserve holes on, minimum
retraction, 0.30 mm wall and 0.20 mm floor allowances. Choose 2D Contour
on the shallow floor perimeter with em6, climb, 600 mm/min, 3 mm maximum
stepdown, zero radial leave and 0.05 mm floor clearance. Use the default
0.9 mm stepover except in the two-pass control. Changing stepover also
changes the stock diagnostic threshold. Compare the geometry independently.

Use the displayed motion in chronological order. At each horizontal section
clip earlier flat-end sweeps to the part of each move reaching the section.
Represent each as the line segment expanded by the tool radius. Sample the
leading semicircle at 0.1° increments every 0.025 mm or less along each
corner stroke, including preparation. Count the angular intervals outside
all prior swept discs. The interior test assumes solid blank material before
the first cut. The tool center stays within the pocket. Sample all four
turns at Z−3.69, −6.68, −9.67, −12.66 and −15.65 mm. The local result
ranged from 93.5° to 95.2° when reversing to conventional milling.

These are geometric samples of display chords. They exclude controller
blending, dynamics and cutter deflection. Replay reported unchecked
controller blending. The stock warning remains valid.

## Floor interaction

The last 0.15 mm of the tool overlaps the rough floor skin. At Z−15.81 and
−15.94 mm every variant reached 180° locally. In a separate trial, setting
wall clearance to 0.25 mm stopped at Z−15.75. At 0.01 mm above each tip
the sampled corner peaks were 93.5°. This leaves a different strip at the
foot of the wall for a subsequent operation. No automatic depth adjustment
is made.
