# CAM trial acceptance checker


For independent generated-part checks against a supplied CAM server build, see the [CAM reliability benchmark](reliability/README.md).
Use the [CAM acceptance metrics workflow](metrics/README.md) for the camcheck coupons, baseline review, fast checks and try-out server refresh.

Use the [persona trial harness](trials/README.md) to prepare a round and score the downloaded programs.

Run the checker on one or more posted LinuxCNC programs for the same part and challenge. The checker uses Python 3.11+ and the standard library. It finds [challenges.json](challenges.json) beside the script, so you can run it from any working directory.

```sh
python3 /path/to/chipwise/cam/acceptance/check_ngc.py trial.ngc \
  --part bracket --challenge no-coolant
python3 /path/to/chipwise/cam/acceptance/check_ngc.py first.ngc second.ngc \
  --part manifold --challenge clamps --stock -55,-40,-43,55,40,0 --json
python3 /path/to/chipwise/cam/acceptance/check_ngc.py trial.ngc \
  --part challenge --part-spec generated-part.json --challenge exclude-region
```

- Select `bracket`, `manifold`, `mold` or `challenge` with `--part` and a challenge ID from the table below with `--challenge`. Generated parts use `--part challenge --part-spec generated-part.json`. The spec provides the finished size as `overall_mm` and the suggested stock bounds as `stock_box_mm`.
- Use `--stock x0,y0,z0,x1,y1,z1` to supply stock bounds in millimeters in the programmed work frame, including for inch programs. Defaults use the sample dimensions or the generated part spec. The default origin is stock top center. `wcs-g55` uses stock min X, min Y, top Z. `oversize-stock` adds 5 mm per XY side and 3 mm on top of the finished part dimensions. [Sample dimensions](../samples/README.md)
- Use `--tool-table path/to/tool.tbl` to supply LinuxCNC tool records for `tool-limit` and `chamfers`. The checker otherwise uses `tool.tbl` beside each input file when present. It reads the tool number `T`, diameter `D` in mm, and optional description after `;`. Program comments can name their tool independently, such as `(T1 D=6 - 2-flute flat end mill)`, or share a line with a T word. Explicit dimensions in comments use their specified units. Bare diameters use the program units.
- Each file has per-check results, physical file line numbers, and a verdict. `--json` includes all evidence lines, notes, the stock box, and numeric statistics. In a batch, any **FAIL** gives exit **1**. With no failures and at least one **MANUAL**, the exit is **2**. All **PASS** gives exit **0**. Rapid clearance warnings leave the verdict unchanged.

## Checks on every program

The checker reports unsupported or malformed blocks, explicit units, program end (M2, M30 or paired `%`), and whether an M3/M4 command and positive S are active for feed moves that reach stock-top height or lower. It reports the coolant commands and coolant state during those moves, warns about rapid travel below stock top inside stock XY, lists loaded tools, and reports maximum commanded RPM and feed in mm/min. Estimated cut time sums modeled feed travel at programmed speed, including feed approaches and retracts. It omits rapids, dwells, tool changes, acceleration and unresolved travel.

The interpreter tracks linear and arc motion in G17/G18/G19, G20/G21, G90/G91, incremental or absolute IJK centers, signed R arcs, G54 through G59.3 work offset selection, tool selection and changes, spindle and coolant state, and common preamble modes such as G40, G43/G49, G61/G64 (including P and Q tolerances), G80, G94 and G97. G92.1 and G92.2 cancel the active local offset without motion. G92.1 also clears the offset values saved by the controller, while G92.2 retains them. Use an axis-free block for either command. The checker uses the programmed path for geometry checks. Put F on a separate block after a units change. LinuxCNC applies F before G20/G21 within the same block. The checker assumes mm before the first units declaration.

G81–G86 and G89 model basic drilling, pecking, tapping and boring travel, including R planes, sticky depth, L repeats and G98/G99 retract modes. G87/G88 require manual cycle review. The checker models the G28 work-coordinate intermediate leg when supplied. For a Z-only G28, it assumes the stored Z clears stock and fixtures and holds XY fixed. The report lists the machine leg for confirmation of the stored height and path at the controller. G28 involving XY and G53 still need controller coordinates for geometry review. Macros, expressions, coordinate-setting commands, rotary axes, inverse-time/feed-per-revolution modes, and active cutter compensation are outside the supported subset. See the [LinuxCNC G-code reference](https://www.linuxcnc.org/docs/2.9/html/gcode/g-code.html#gcode:g28-g28.1).

Vertical G33.1 uses Z and K pitch. The checker includes the nominal synchronized plunge and return at pitch times RPM. Spindle reversal overtravel requires controller and setup data.

## Challenge rules

| ID | Program evidence and remaining review |
| --- | --- |
| `material-ti` | Checks M8 during feed cuts. Review Ti-6Al-4V surface speed, chipload consistency and tool stickout. |
| `material-delrin` | Fails explicit positive G4 or modeled cycle dwell. Review rubbing and the single full-depth, springless finishing pass. |
| `finish-ra` | Manual review of a dedicated climb pass, 0.2 mm allowance, small stepover and measured Ra 0.8 µm. |
| `finish-pattern` | Manual review of one-way, X-parallel finishing on the large top face. |
| `chamfers` | Looks for a cutter identified as a 90° chamfer mill during feed cuts. Accepts Fusion's taper half-angle convention, such as `TAPER=45deg`. Review 0.5 mm × 45° geometry on the outer top profile and every hole. |
| `exclude-region` | Checks feed and rapid paths against the 20 × 20 mm box at the part's min-X/min-Y corner, through the part depth. For samples, the checker centers the part in XY and aligns its top with stock top. For generated parts, it uses the datum box from the spec. |
| `clamps` | Checks two boxes centered at program X=0 on the min-Y and max-Y stock edges. Each box is 25 mm along X, 15 mm along Y and 20 mm above stock top. |
| `vise-low-grip` | Checks against 150 mm-wide jaw proxies centered along X, extending out from the two stock Y faces for the bottom 6 mm. Also rejects feed on or outside the stock sides below stock bottom + 6 mm. The jaw proxies extend outward without a specified jaw thickness. |
| `tool-limit` | Matches loaded tools against the listed types, diameters, flute counts and spot angle. Incomplete or conflicting tool metadata requires manual review. Selecting a T number without M6 does not count as loading it. |
| `low-hp` | Checks positive S commands and cutting RPM against 6000–24000 rpm. Verify the 0.8 kW power limit against material, engagement and tool data. |
| `oversize-stock` | Manual verification in stock simulation that facing removes the top 3 mm and profiling removes the 5 mm on each side. |
| `tabs` | Looks for four raised plateaus about 3 mm wide and 1 mm high on a final-depth feed run spanning most of the stock in XY. Review outside-profile placement and ramped forms in simulation. |
| `no-coolant` | Requires M7 and rejects M8. The generic coolant report shows when M7 was active during cuts. Verify the controller maps M7 to air blast and the cutting data suits it. |
| `adaptive` | Manual review that all pockets use adaptive roughing at ≤10% radial engagement with the selected cutter. |
| `wcs-g55` | Requires G55 on work-coordinate moves, including rapids. Allows a Z-only `G91 G28 Z0` retract followed by a tool change before any other motion. Confirm the stored G28 Z and its clearance path at the controller. Confirm the actual G55 offset locates stock min X, min Y, top Z at the program origin. |
| `inch-output` | Optional checker challenge outside the trial catalog. Requires G20 on every motion. |

Geometry rules intersect programmed tool-tip line segments with closed boxes. They represent arcs with sampled chords (nominal 0.01 mm chord error) and inspect available endpoints during initial positioning from an unknown location. A stock box applies to the first work frame. Unresolved lateral rapids at fixture height, machine legs or independent work frames yield **MANUAL** on geometry rules when no modeled violation is found. Check tool and holder sweep, initial position, real offsets, controller blending, and machine travel in the full setup simulation. The automated verdict covers the program evidence in the table.

Generated part specs use millimeters in the suggested stock-top-center frame. Both `stock_box_mm` and each box in `feature_boxes_mm` use `minimum` and `maximum` XYZ arrays. `exclude-region` requires the `feature_boxes_mm` entry named `exclude-region`. With `--stock`, that box keeps its position relative to the supplied stock's top center, including any allowance above the top of the finished part.

Run the checker tests from the repository root.

```sh
nix develop -c python -m pytest -q cam/acceptance
```

Run the native workholding regression to plan and post both sample parts and check the resulting programs for `clamps`, `vise-low-grip`, and `exclude-region`.

```sh
nix develop -c cargo test --locked -p chipwise-cam --test workholding
```
