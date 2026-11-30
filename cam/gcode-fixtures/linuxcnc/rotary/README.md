# Rotary simulation fixtures

The stock descriptions give the work-coordinate bounds, starting joint positions, and physical tool dimensions. Cylinder stock runs along X, with its centreline at Y0 Z0. The programs use an unwrapped A axis parallel to X. The two helical programs use different feed modes to command the same nominal 106⅔-second helical block.

The four indexed pockets have a 10 × 10 mm envelope, 3 mm corner radii, and a depth of 1 mm. The 6 mm cutter follows the perimeter of a 4 × 4 mm square, covering its interior as well. Total expected removal is `4 × (16 + 48 + 9π)` mm³. The helical cut runs from X4 to X36, leaving room for both spherical end caps. Integrating the cutter envelope clipped to the cylinder gives an expected removal of 461.65 mm³.

The deep helix uses the same joint motion with a 0.5 mm deeper radial cut. Its test constructs the target mesh from the nominal 1 mm groove. The rapid case indexes with the ball still below the stock surface and labels the offending line in the program.

Run a positive case from the repository root.

```sh
nix develop -c cargo run --release -p chipwise-gcode-cli -- sim \
  cam/gcode-fixtures/linuxcnc/rotary/helix-g93.ngc \
  --machine mymill_feeds/profiles/machines/pm728vt.yaml \
  --stock cam/gcode-fixtures/linuxcnc/rotary/helix-stock.json --json
```
