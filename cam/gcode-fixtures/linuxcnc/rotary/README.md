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

## TCP side slots

The four-axis B head uses G43.4 and the five-axis AC table uses G43.5. Each program tilts in clearance, then feeds a 4 mm flat cutter along the side of a 20 × 12 × 12 mm blank. The 1 mm-deep slot follows a 6 mm centreline. Including its round ends, the expected removal is `4 × 6 + 4π` mm³.

The AC profile stacks the C table inside the A tilt. The pivots are deliberately offset. The parked A0 pose gives a TCP singularity warning before the cut. At A90 C90 the part-frame spindle direction is +X, as it is for the head at B90. G93 specifies 4 s for the coordinated tilt, 3 s for entry, and 6 s for cutting the slot.

The matched `tcp/table-ac-vector-reference.ngc` and `tcp/table-ac-vector.ngc` programs stage A40 C330 in clearance. Their G43.5 TCP blocks specify the same two poses using rotary words and scaled I/J/K tool vectors respectively. The vector inverse crosses the C360 seam along the preselected branch. Both programs cut the side slot at A90 C450. The CLI test compares removed volume within 0.5% and checks both final angles.
