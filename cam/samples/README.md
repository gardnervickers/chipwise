# Acceptance sample parts

Made by `make_samples.py` (build123d 0.13): `python make_samples.py .`

- `bracket.step` 120 x 80 x 25: stepped shoulders (25/15/8), open slot, 6 mm slot, counterbored holes, M5 tap-drill holes, through holes, round pocket, chamfered top edges. One setup plus profile.
- `manifold.step` 100 x 70 x 40: two-sided. Deep 22 mm pocket with 3 mm corners and an island boss, thin 2.5 mm wall, tapped-hole pattern, bottom pocket and holes, side-open step.
- `mold.step` 110 x 80 x 35: 3D surfaces. Filleted dome boss, spherical recess, 8 degree drafted pocket with filleted floor.
- `shaft.step` 24 mm diameter x 60 round bar along X, for rotary work. A wrapped pocket 20 long and 40 degrees wide with a floor 2 mm below the surface and radial walls, a 1.5 mm deep flat on the opposite side, a 5 mm cross hole through the flat. `shaft-groove.step` adds a groove 5 mm wide and 1.5 mm deep all the way around at x 3 to 8; it is a test fixture for the wrapped pocket, because a 3-axis plan cannot finish that groove. Opens with bar stock along X on the PM-728VT, held in a 125 mm chuck on the A axis: its jaws grip 10 mm of bar with 10 mm more between them and the part.
- `bearing-block.step` two bearing blocks in one part, 50 x 36 x 36 along X with R8 corners, cut from 46 mm round bar for rotary work. A slot 16 wide and 18 deep along X splits the body into two blocks on a common base; each block has a 22 mm bore for a 608 bearing, both on one axis along Y across the slot. Opens with 46 mm bar along X on the PM-728VT, held in a 125 mm chuck on the A axis at its left end: the jaws grip 10 mm of bar with 25 mm more between them and the part, so the holder clears the jaws when the tool reaches the part's held end. Zero on the bar's axis at the part's left end.

The two rotary samples open from authored jobs, `shaft.job.json` and `bearing-block.job.json`: the bar, the machine, the zero and every toolpath at the angle it is written at. Nothing is added when they open. The other samples open with the toolpaths the app suggests for their faces.

To rebuild one sample: `python make_samples.py . shaft`.

`../acceptance/challenges.json` lists the shop challenges given at random to persona test agents.
