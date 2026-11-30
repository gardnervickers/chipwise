# chipwise-engagement

Measure the fresh material a moving cutter encounters at a point on its toolpath. The Rust library accepts initial stock and ordered tool-tip motions. Both the JSON-lines utility and the simulator use that library. It has no dependency on a renderer, CAM planner, feeds calculator, or machine profile.

## Geometry contract

Use millimetres in one workpiece coordinate system. A `Move` has two XYZ endpoints, a cutter, an axis direction (+Z or −Z from tip toward spindle), and a rapid flag. Linearize circular and helical paths to the chord tolerance required by the application. The browser uses the CAM server's display chords, which target 0.05 mm sagitta with a limit of 4,096 chords per curve. The library retains the precision of the supplied f64 coordinates.

Start with a union of solid boxes or implement `StockColumns` for existing rest stock. The latter returns the sorted solid Z intervals at an XY point and can represent holes, internal voids and sloped surfaces. The swept-stock index subtracts each preceding cutter's finite envelope, including opposite-side and mixed-tool cuts. Tool changes and disconnected moves create no implied cutting links. Rapids and zero-length chords remove no stock.

Flat, ball, bull-nose and conical tools have a radius and cutting length measured from the tip. Cones can have a flat tip land. The envelope assumes a rotating cutter with continuous cutting edges along its nose and flank. This model applies to cuts accessible with that tool. For these four primitives, cutting is defined on the nose and flank. The caller supplies separately modeled active edges for tooth loads. Shank and holder collisions, chip evacuation, runout and machine dynamics require additional inputs. A known-size unsupported cutter makes subsequent overlapping measurements uncertain. A cutter with unknown dimensions can affect all later cuts.

## Adding a cutter

Implement `CutterGeometry` with bounding dimensions, swept Z intervals for a column, and local cutting contact for an azimuth. Register it in a `GeometryCatalog`; use the returned `Tool` in moves and pass that same catalog to `EngagementModel::with_geometries`. The engine retains the stock history, clips queries to the finite envelope and combines sector measurements. Checked stock queries propagate invalid provider output. A provider owns the consistency of its sweep and contact definitions. The annular cutter in [the integration tests](tests/annular_plugin.rs) shows how a provider outside the library models an inner cutting rim and a central bore.

A host can register a named descriptor factory with `CutterDescriptors::register` and supply it to `JsonSession::new`. The supplied binary includes `bands` for stacks of coaxial cutting disks. For example, this descriptor gives two cutting rims separated by an uncut gap. Touching disks expose only the wider disk’s shoulder. Both exposed end faces cut. The bands describe cutting material only; a shank in a gap needs its own clearance model.

```json
{"shape":"bands","bands":[{"bottom":0,"top":1,"radius":4},{"bottom":3,"top":4,"radius":2}]}
```

The browser passes a tool catalog row’s `engagementGeometry` descriptor to the native estimator. Its heightfield display supports the original four profiles. Under the surface, the native verifier retains disjoint vertical stock intervals for custom cutters.

## Measurements

Call `EngagementModel::sample(move_index, fraction)` in any order. The result uses fresh stock at the queried pose in the direction of travel. At a shared point, fraction zero samples material just inside the new chord and fraction one approaches the end along the completed chord. Changing direction can make the two values differ. A straight cut gives the same answer at an interior collinear join as it does on an unsplit move.

| Field | Interpretation |
| --- | --- |
| `contact_arcs_deg`, `angle_deg` | Intervals and total azimuth where positive flute height advances into material, including curved noses. Zero degrees points along XY feed (+X for an axial move). Positive angles turn toward world +Y from +X. |
| `axial_depth_mm` | Largest summed axial length in contact at any one azimuth. Gaps between stock layers contribute zero. |
| `end_contact_fraction` | Planar projection of the advancing end or nose contact divided by nominal cutter disk area. A flat plunge can have 100% end contact with 0° flank engagement. |
| `swept_area_mm2` | Estimated new volume per millimetre of tip travel. Integrates the contact surface projected normal to the feed. Multiply by actual feed in mm/min for geometric removal in mm³/min. |
| `rapid_contact` | Sampled overlap or advancing contact of the finite cutter on a programmed rapid. Rapid removal is zero. |
| `status` | `ok`, `unsupported`, or `uncertain`. Unavailable scalar measurements serialize as null. |

Straight cutter sweeps use a continuous geometric envelope. Surface integration defaults to 2° sectors and 32 radial/profile bands. Lower `angular_step_deg` and increase `profile_bands` to check convergence on thin features. Features between sample rays, between radial samples, or between trace poses can be missed. A trace peak is the largest sampled value. Narrow gaps and near-tangent transitions warrant finer sampling.

For force consumers, `sample_detailed` (JSON sample option `"detail":true`) adds sparse azimuth sectors with local axial depth, projected contact area per radian and fresh volume per travel per radian. Omitted sectors have zero measures. Unsupported and uncertain samples omit the field. A sector combines all cutting surfaces at that azimuth. Use `edge_probe` to ask whether a particular radius, height, azimuth and outward normal encounters fresh material, including self-shadowing by the current chord.

## Per-edge cutting force

Define the teeth independently of the rotating envelope. Each quadrature station has a radius, height, outward meridian normal, helix phase, width, actual edge length and feed since the preceding tooth passage. `EdgeForceModel` evaluates only stations advancing into remaining stock. At a specified shaft phase it returns the signed XYZ load on the cutter and torque about the tip-to-spindle axis. Over a revolution it reports the mean vector and the largest sampled resultant. A caller can supply shear and edge coefficients or implement `EdgeForceLaw` for a different force law. A law can reject cuts outside its calibration range. The explicit-edge JSON protocol and measured validation are described in [Force-limited roughing](../../docs/force-limited-roughing.md).

## Composing with feeds and speeds

The included example creates a slot, shifts the cutter a quarter diameter, and queries the steady side pass. At that pose the fresh cross-section is a rectangle, so its width is swept area divided by engaged depth. It sends those dimensions to `chipwise_feeds::recommend_cut` and checks the two computations of removal rate. Intermittent contact, a helix, or a shaped cutter can have the same angle and a different cross-section. Their swept area can still be combined with feed to estimate removal.

```sh
nix develop -c cargo run -p chipwise-engagement --example side_pass_feeds
nix develop -c cargo test -p chipwise-engagement
```

## JSON-lines utility

Run `nix develop -c cargo run --release -p chipwise-engagement` and send one JSON object per line. Each reply is one JSON object. This full-width example returns approximately 180°, 2 mm axial contact, zero end contact and 24 mm³/mm.

```json
{"stock":{"min":{"x":0,"y":0,"z":-8},"max":{"x":30,"y":24,"z":0}},"moves":[{"from":[2,12,-2],"to":[22,12,-2],"dir":1,"kind":"cut","tool":{"shape":"flat","radius":6,"fluteLength":8}}],"samples":[{"index":0,"fraction":0.5}]}
```

Send a program without `samples` to receive `{"ready":true}`. Then send batches such as `{"samples":[{"index":0,"fraction":0.25}]}` on the same stream. Sample indexes refer to the zero-based position of a move in the program. Use `kind:"rapid"` for positioning moves and `kind:"cut"` for cutting moves, including entries and links. Optional program settings use `angularStepDeg` and `profileBands`. JSON stock accepts one box or an array of boxes. Custom stock providers use the Rust interface.
