# Acceptance sample parts

Made by `make_samples.py` (build123d 0.13): `python make_samples.py .`

- `bracket.step` 120 x 80 x 25: stepped shoulders (25/15/8), open slot, 6 mm slot, counterbored holes, M5 tap-drill holes, through holes, round pocket, chamfered top edges. One setup plus profile.
- `manifold.step` 100 x 70 x 40: two-sided. Deep 22 mm pocket with 3 mm corners and an island boss, thin 2.5 mm wall, tapped-hole pattern, bottom pocket and holes, side-open step.
- `mold.step` 110 x 80 x 35: 3D surfaces. Filleted dome boss, spherical recess, 8 degree drafted pocket with filleted floor.
- `shaft.step` 24 mm diameter x 60 round bar along X, for rotary work. A wrapped pocket 20 long and 40 degrees wide with a floor 2 mm below the surface and radial walls, a 1.5 mm deep flat on the opposite side, and a 5 mm cross hole through the flat. Opens with bar stock along X; pick a machine with a rotary to machine it.

To rebuild one sample: `python make_samples.py . shaft`.

`../acceptance/challenges.json` lists the shop challenges given at random to persona test agents.
