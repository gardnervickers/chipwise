# Finishing limits found by the saddle and lobe benchmarks

These are planner, linker and simulator behaviours that the [#378](https://github.com/gardnervickers/chipwise/issues/378) benchmarks measured but did not change. Each has its reproduction, the rule that explains it where one was established, and what remains open. The benchmark protocol and the comparisons themselves are in the [lobe study](2026-12-12-saddle-lobe.md) and the [refinement study](2026-12-11-saddle-refinement.md).

All runs used the `saddle` example on the NixOS build host, two Rayon threads, quick profile.

## 1. Entry ramps may dip below the finished pass by the Contact share of the job tolerance

**Rule.** `RampAlongPass` and `RampZigzag` entries are straight lines down to the first pass sample. `clears_pass` in `crates/chipwise-camcore/src/link/entry.rs` accepts a ramp whose height stays within the Contact share of the job tolerance below the pass profile. Where the pass curves upward along its first run, the ramp chord lies under it, and the pass lies on the part. The ramp can therefore cut into the design surface by up to that share, plus the shares spent after linking (fitting and post). `ToleranceBudget::finishing()` gives Contact 30% of the total. The default job finish tolerance is 0.1 mm (`DEFAULT_FINISH_TOLERANCE_MM`), so the linker may accept a 30 µm dip.

**Evidence.** The shifted-grid sampled low of the 2 µm-mesh Scallop saddle was the linked ramp in both tolerances. The value after decoding scales with the job tolerance, and stays inside its Contact share plus the later shares:

| Case | Job tolerance | Contact share | Sampled low after decoding | Linked source |
|---|---:|---:|---:|---|
| `--probe scallop 0.002` | 0.1 mm | 30 µm | −8.780 µm | Ramp, pass 0 |
| `--probe scallop 0.002 --tolerance 0.01` | 0.01 mm | 3 µm | −3.549 µm (centred grid −2.239 µm) | Ramp, pass 2 |
| `--probe y6 0.005 --machine xyzbc-head-head --swing` | 0.1 mm | 30 µm | −4.132 µm | Ramp, pass 16 |
| `--probe y6 0.005 --machine xyzbc-head-head --swing --tolerance 0.01` | 0.01 mm | 3 µm | +1.495 µm, no sampled penetration | Ramp, pass 20 |

The resolved, unlinked passes stay above the design at these points (+9.83 and +11.88 µm for the 0.01 mm Scallop case, +6.68 µm for the swing). The first drop appears in the linked path, and decoding changes it by under 0.08 µm. The 0.1 mm rows are from the [refinement study](2026-12-11-saddle-refinement.md). The head-head swing is a materially different case: a 6 mm ball on an adaptive Y raster with continuous tool tilt, against the 6 mm Scallop on a three-axis machine. At the tighter tolerance its lowest sampled point is still on an entry ramp, but above the design on both grids.

**Open.** A ramp check against the part itself, or a ramp that follows the pass profile, would remove the dip without tightening the whole budget. Tightening the job tolerance tenfold raised cold planning from 1.4 s to 13.3 s for the Scallop and from 0.81 s to 27.4 s for the swing.

## 2. Mesh-located finishes cut convex designs by the tessellation chord

**Rule.** The Scallop and rotary finishes locate the tool on the imported mesh. On a convex face every facet lies inside the design, so a tool touching the facets cuts the design by up to the mesh's chord deviation. The STEP import's deflection is set when the part is imported (`Part::from_step` or `Part::from_step_with_mesh_limit`) and is not tightened to the job's Tessellation share.

**Evidence.** On the eccentric lobe, the continuous rotary finish penetrated the analytic lobe by 12.07 µm on the default mesh (316 triangles, 22.6 µm nominal deflection) at all three cusp requests, and by 4.62 µm on a 2 µm mesh (920 triangles). Setting the job tolerance to 0.01 mm (a 3 µm Tessellation share) left the default-mesh penetration at 12.09 µm and brought the 2 µm-mesh penetration to 1.82 µm. The mesh bounds most of the error, and the job's Contact share the rest. The sampled lows were on finishing moves throughout the band, not at entries.

**Open.** Either the import should meet the job's Tessellation share or the finish should offset its contact by the known chord deviation on convex faces. Neither was changed here.

## 3. A tight rotary finish exceeds the dexel sweep reference cap

`--lobe --continuous --tolerance 0.01` asked for a 5 µm cusp. The rotary finish planned, but its stock commit failed with `Program needs more than 64000000 sweep references in one dexel axis. Later operations use the last good stock.` The posted replay then lacked the finish, and the reference found the whole 214.9 mm² measured band uncovered by any finishing motion. The benchmark treats the rung as incomplete. Peak RSS of that process was 6.3 GB.

## 4. Indexed lobe roughing and finishing at the default tolerance is held

With the default 0.1 mm tolerance and the default mesh, `--lobe --angles 0,90,180,270` planned every operation, but posting returned `Blocked(["Cutter contacts stock during a rapid"])`. The same four indexes posted at a 0.01 mm job tolerance, and with the 2 µm mesh at 0.1 mm. Three indexes, `--angles 0,120,240 --mesh 0.002`, were held with the same finding at all three cusp requests. The finding was not located: those runs kept only the summary lines, and the client now records every verification finding with its line and operation in the JSON. A rapid that the planner's stock model clears and the posted replay does not is a disagreement between the two, not a choice of angles.

## 5. The continuous trunnion swing exceeds a lowering work limit

Carried over from the [refinement study](2026-12-11-saddle-refinement.md): `--probe y6 0.005 --machine generic-tcp-trunnion --swing` fails with `This motion needs more steps than lowering allows`, which is `LoweringError::WorkLimit`. Several caps in `crates/chipwise-kinematics/src/lower_select.rs`, `lower_links.rs` and `lower_motion.rs` raise it. Which one this motion meets was not established, and the head-head swing of the same path lowers.

## 6. The gate's preparation stock grows with a tight case tolerance

Not new, recorded for completeness: the gate's preparation stock is sampled at most `tolerance·√2` apart, so a gate slice with a 5 µm case tolerance on a 26 mm bar asks for a 3677-cell axis and is refused at configuration. The lobe gate slice uses a 10 µm tolerance for this reason.
