//! Clearance against the part with a cutting-only removal authorization.
//!
//! Classify bounded cells against the cutter, original part and authorization.
//! A cell is discarded only if at least one of the three proves it cannot
//! contain forbidden contact. Unresolved cells fail closed. This does not
//! construct a new part boundary, and keeps the original part for the
//! shank, holder, fixtures and all other obstacles.

use chipwise_geom::{
    Aabb3, Point3, Vec3,
    removal::{RemovalVolume, RemovalVolumes},
};

use super::{
    narrow::{Distance, Precision, Witness},
    scene::DistanceSource,
    solid::{PlacedTool, Solid},
    support::ToolPose,
};

const MAX_CELLS: usize = 4096;
/// Pieces of one chord certified again after it runs out of cells.
const MAX_PIECES: usize = 64;

pub(super) fn distance(
    source: &dyn DistanceSource,
    removal: &RemovalVolumes,
    placed: &PlacedTool,
    solid: &Solid,
    precision: Precision,
) -> Distance {
    // The cutter's signed distance is 1-Lipschitz. Expanding the cutter by
    // a fixed radius certifies that much further movement of any tool point.
    let reserve = precision.tolerance.min(0.01);
    let result = blocked(source, removal, placed, solid, Point3::ZERO, reserve);
    let lower = if result.is_none() {
        reserve
    } else {
        f64::NEG_INFINITY
    };
    Distance {
        witness: result.and_then(|blockage| {
            let Blockage::Inside(point) = blockage else {
                return None;
            };
            let local = placed.local(point);
            let feature = solid.feature_at(local);
            Some((
                Witness {
                    obstacle: point,
                    tool: point,
                    face_id: None,
                    distance: solid.distance(local, false).0.min(0.0),
                    buried: true,
                },
                feature,
            ))
        }),
        lower,
        continuous_lower: lower,
        open_probe: None,
        legacy_lower_range: None,
    }
}

/// Certify the entire cutter translated along a chord, with an enclosure
/// radius for any departure of the actual trajectory from that chord.
pub(super) fn chord_clear(
    source: &dyn DistanceSource,
    removal: &RemovalVolumes,
    solid: &Solid,
    from: ToolPose,
    end: Point3,
    reserve: f64,
) -> bool {
    let travel = end - from.tip;
    let placed = PlacedTool::new(from);
    match blocked(source, removal, &placed, solid, travel, reserve) {
        None => true,
        Some(Blockage::Inside(_)) => false,
        // A long chord splits its cells mostly across the travel, which
        // can exhaust the cell budget beside a tilted axis. The swept
        // volume of the chord is the union of those of consecutive
        // pieces on it, so clear pieces prove the chord clear. Each piece
        // is short enough to split its cells in every direction.
        Some(Blockage::Unresolved) => {
            let span = 2.0 * solid.r_max;
            let length = travel.length();
            if length.is_nan() || length <= span {
                return false;
            }
            let mut pieces = (length / span).ceil();
            if length / pieces > span {
                pieces += 1.0;
            }
            if pieces > MAX_PIECES as f64 {
                return false;
            }
            let pieces = pieces as usize;
            let at = |i: usize| {
                if i == pieces {
                    end
                } else {
                    from.tip + travel * (i as f64 / pieces as f64)
                }
            };
            (0..pieces).all(|i| {
                let (start, stop) = (at(i), at(i + 1));
                let placed = PlacedTool::new(ToolPose {
                    tip: start,
                    axis: from.axis,
                });
                blocked(source, removal, &placed, solid, stop - start, reserve).is_none()
            })
        }
    }
}

enum Blockage {
    Inside(Point3),
    Unresolved,
}

fn blocked(
    source: &dyn DistanceSource,
    removal: &RemovalVolumes,
    placed: &PlacedTool,
    solid: &Solid,
    travel: Vec3,
    reserve: f64,
) -> Option<Blockage> {
    let bounds = source.bounds()?;
    if !bounds.min.is_finite() || !bounds.max.is_finite() || !bounds.min.cmple(bounds.max).all() {
        return Some(Blockage::Unresolved);
    }
    let tool = placed.bounds(solid).expanded(reserve);
    let region = Aabb3 {
        min: bounds.min.max(tool.min + travel.min(Vec3::ZERO)),
        max: bounds.max.min(tool.max + travel.max(Vec3::ZERO)),
    };
    if !region.min.cmple(region.max).all() {
        return None;
    }
    let candidates: Vec<_> = removal
        .cells()
        .filter(|cell| cell.bounds().intersects(&region))
        .collect();
    Check {
        source,
        removal: &candidates,
        placed,
        solid,
        reserve,
        remaining: MAX_CELLS,
        world_axes_in_tool: Vec3::AXES.map(|axis| placed.local_vector(axis).abs()),
        travel: placed.local_vector(travel),
        // The cross section controls long horizontal passes. A short sweep
        // is dominated by the tool footprint and needs compact boxes in
        // every direction to certify the nearby part boundary.
        split_weight: if travel.length() > 2.0 * solid.r_max {
            Vec3::ONE - travel.normalize_or_zero().abs() * 0.99
        } else {
            Vec3::ONE
        },
    }
    .blocked(region)
}

struct Check<'a> {
    source: &'a dyn DistanceSource,
    removal: &'a [&'a RemovalVolume],
    placed: &'a PlacedTool,
    solid: &'a Solid,
    reserve: f64,
    remaining: usize,
    world_axes_in_tool: [Vec3; 3],
    travel: Vec3,
    split_weight: Vec3,
}

impl Check<'_> {
    fn blocked(&mut self, bounds: Aabb3) -> Option<Blockage> {
        let point = bounds.center();
        let extent = bounds.extent();
        let radius = extent.length() / 2.0;
        let local = self.placed.local(point);
        let [x, y, z] = self.world_axes_in_tool;
        let local_half = (x * extent.x + y * extent.y + z * extent.z) / 2.0;
        let ab = self.travel.truncate();
        let xy = local.truncate();
        let t = if ab.length_squared() > 0.0 {
            (xy.dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let transverse_half = local_half.truncate();
        let xy_gap = (xy - transverse_half - ab.max(chipwise_geom::Vec2::ZERO))
            .max(ab.min(chipwise_geom::Vec2::ZERO) - xy - transverse_half)
            .max(chipwise_geom::Vec2::ZERO);
        let closest_radius = xy_gap
            .length()
            .max((xy - t * ab).length() - transverse_half.length());
        let z_middle = local.z - self.travel.z * 0.5;
        let z_half = local_half.z + self.travel.z.abs() * 0.5;
        let roundoff = self
            .solid
            .roundoff(point.abs().max_element().max(self.travel.length()));
        let z_min = z_middle - z_half - self.reserve - roundoff;
        let z_max = z_middle + z_half + self.reserve + roundoff;
        if z_min > self.solid.z_high
            || z_max < self.solid.z_low
            || closest_radius > self.solid.slab_radius(z_min, z_max) + self.reserve + roundoff
        {
            return None;
        }
        if self.removal.iter().any(|cell| cell.covers_box(bounds)) {
            return None;
        }
        // A connected box with no boundary in it has constant occupancy
        // on a closed solid. This proves long cells beside a wall where
        // the circumscribed ball would reach the part. An empty boundary
        // query alone also occurs deep inside solid material. On open
        // meshes winding can cross the threshold away from any triangle.
        if self.source.signed_distance_is_lipschitz()
            && let Some(bvh) = self.source.boundary_bvh()
            && let Ok(false) = bvh.any_triangle_in_aabb(&bounds.expanded(roundoff))
            && !self.source.contains(point)
        {
            return None;
        }
        // An elongated cell beside a selected chain rarely fits an
        // exterior ball. Split it first and keep the same exterior proof
        // on local cells.
        if extent.max_element() <= 2.0 || self.removal.is_empty() {
            let Some(hit) = self.source.nearest_boundary(point) else {
                return Some(Blockage::Unresolved);
            };
            let distance_to_part = point.distance(hit.point) - roundoff;
            if distance_to_part > radius {
                if self.source.signed_distance_is_lipschitz() {
                    if !self.source.contains(point) {
                        return None;
                    }
                } else {
                    let (inside, clear) = self.source.open_probe(point, distance_to_part);
                    if !inside && clear > radius {
                        return None;
                    }
                }
            }
            // Test one actual pose on the chord for a blocked center. A
            // positive result only lets the subdivision fail sooner.
            let relative = local - self.travel * t;
            if self.solid.distance(relative, false).0 < -roundoff
                && !self.removal.iter().any(|cell| cell.contains(point))
                && distance_to_part > 0.0
                && self.source.contains(point)
            {
                return Some(Blockage::Inside(point));
            }
        }
        if self.remaining == 0 || radius <= self.reserve / 16.0 {
            return Some(Blockage::Unresolved);
        }
        self.remaining -= 1;
        let axis = (extent * self.split_weight).max_position();
        let mut first = bounds;
        first.max[axis] = point[axis];
        let mut second = bounds;
        second.min[axis] = point[axis];
        self.blocked(first).or_else(|| self.blocked(second))
    }
}

#[cfg(test)]
mod tests {
    use chipwise_cutter::{Cutter, CutterShape};
    use chipwise_geom::{MeshBuildOptions, TriMesh, Unit3, removal::RemovalPlane};

    use crate::clearance::{
        ClearanceScene, LinearMove, SweepOptions, SweepStatus, clearance, gouge,
        scene::MeshSource,
        solid::prepare_assembly,
        swept_gouge,
        test_support::{assembly, box_mesh},
    };

    use super::*;

    #[test]
    fn long_cells_in_a_pocket_need_no_splits_but_solid_and_boundary_still_block() {
        // Pocket walls are at x = ±1.25 mm. A 6 mm long sweep just
        // inside the wall cannot fit an exterior ball. Its box fits.
        let mesh = crate::clearance::test_support::pocket();
        let source = MeshSource::new(&mesh);
        let tool = assembly(
            Cutter::new(CutterShape::Flat { diameter: 0.4 }, 0.5).unwrap(),
            2.0,
            0.4,
        );
        let cutting = prepare_assembly(&tool).unwrap().cutting;
        let check = |x| {
            let placed = PlacedTool::new(ToolPose {
                tip: Point3::new(x, -3.0, 2.0),
                axis: Unit3::Z,
            });
            let bounds = Aabb3 {
                min: Point3::new(x - 0.2, -3.2, 2.0),
                max: Point3::new(x + 0.2, 3.2, 2.5),
            };
            Check {
                source: &source,
                removal: &[],
                placed: &placed,
                solid: &cutting[0],
                reserve: 0.,
                remaining: 0,
                world_axes_in_tool: Vec3::AXES,
                travel: Vec3::Y * 6.,
                split_weight: Vec3::ONE,
            }
            .blocked(bounds)
        };
        assert!(check(1.04).is_none(), "0.01 mm clear");
        assert!(check(1.05).is_some(), "touching the wall");
        assert!(check(1.06).is_some(), "crossing with center in air");
        assert!(
            check(-2.5).is_some(),
            "inside a wall with no boundary in the cell"
        );
    }

    #[test]
    fn short_tangential_bore_chamfer_sweep_keeps_its_clearance_bound() {
        let part = crate::clearance::test_support::bore(); // radius 2, top at Z0
        let cutter = Cutter::new(
            CutterShape::Chamfer {
                diameter: 6.0,
                tip_diameter: 0.5,
                half_angle: std::f64::consts::FRAC_PI_4,
            },
            4.0,
        )
        .unwrap();
        let tool = assembly(cutter, 12.0, 6.0);
        let mut scene = ClearanceScene::new();
        scene.add_part("bore", &part, 0.0, 0.0).unwrap();
        // Local triangular authorization on the positive-X rim. Its sloped
        // face meets the top at X2.22. The rest of the ring stays protected.
        let cell = RemovalVolume::new(
            Aabb3 {
                min: Point3::new(1.90, -0.65, -0.31),
                max: Point3::new(2.30, 0.65, 0.08),
            },
            vec![RemovalPlane {
                at: Point3::new(2.22, 0.0, 0.0),
                normal: Unit3::new(Vec3::new(1.0, 0.0, -1.0)).unwrap(),
            }],
        )
        .unwrap();
        scene.set_authorized_removal(RemovalVolumes::new(vec![cell]));
        let check = |z| {
            let pose = |y| ToolPose {
                tip: Point3::new(1.70, y, z),
                axis: Unit3::Z,
            };
            let chord = LinearMove::new(pose(-0.08), pose(0.08), &tool).unwrap();
            swept_gouge(&scene, &tool, &chord, SweepOptions::default())
                .unwrap()
                .status
        };
        assert!(matches!(check(-0.21), SweepStatus::Clear));
        assert!(!matches!(check(-0.44), SweepStatus::Clear));
    }

    #[test]
    fn authorization_covers_only_cutting_and_checks_the_middle_of_sweeps() {
        let part = box_mesh(Point3::ZERO, Point3::splat(4.0));
        let tool = assembly(
            Cutter::new(CutterShape::Flat { diameter: 0.4 }, 0.5).unwrap(),
            2.0,
            0.4,
        );
        let pose = |x| ToolPose {
            tip: Point3::new(x, 2.0, 3.8),
            axis: Unit3::Z,
        };
        let mut scene = ClearanceScene::new();
        scene.add_part("part", &part, 0.0, 0.0).unwrap();
        let ends = [0.8, 3.2];
        let cells = ends.map(|x| {
            RemovalVolume::new(
                Aabb3 {
                    min: Point3::new(x - 0.35, 1.5, 3.7),
                    max: Point3::new(x + 0.35, 2.5, 4.1),
                },
                vec![RemovalPlane {
                    at: Point3::new(x, 2.0, 3.7),
                    normal: -Unit3::Z,
                }],
            )
            .unwrap()
        });
        scene.set_authorized_removal(RemovalVolumes::new(cells.into()));
        for x in ends {
            let pose = pose(x);
            assert!(!gouge(&scene, &tool, pose, 0.01).unwrap().gouging);
            assert!(clearance(&scene, &tool, pose, 0.01).unwrap().ok);
        }
        assert!(gouge(&scene, &tool, pose(2.0), 0.01).unwrap().gouging);
        let line = LinearMove::new(pose(ends[0]), pose(ends[1]), &tool).unwrap();
        let sweep = swept_gouge(&scene, &tool, &line, SweepOptions::default()).unwrap();
        assert!(!matches!(sweep.status, SweepStatus::Clear));
        let deep = ToolPose {
            tip: Point3::new(ends[0], 2.0, 3.4),
            axis: Unit3::Z,
        };
        assert!(!clearance(&scene, &tool, deep, 0.01).unwrap().ok);
    }

    #[test]
    fn long_tilted_withdrawal_from_a_shallow_groove_is_certified_in_pieces() {
        // A block whose top face is normal to a radial axis of a 4th-axis
        // job (issue #224). A 2 mm flat cutter sits 0.5 mm deep in an
        // authorized groove and withdraws 10.47 mm along its axis.
        let axis = Unit3::new(Vec3::new(0.0, 0.943, 0.333)).unwrap();
        let out = axis.get();
        let across = Vec3::new(0.0, out.z, -out.y);
        let flat = box_mesh(Point3::splat(-10.0), Point3::new(10.0, 10.0, 0.0));
        let mesh = TriMesh::new(
            flat.vertices()
                .iter()
                .map(|p| Vec3::X * p.x + across * p.y + out * p.z)
                .collect(),
            flat.triangles().to_vec(),
            flat.face_of().to_vec(),
            flat.faces().to_vec(),
            MeshBuildOptions::default(),
        )
        .unwrap();
        let source = MeshSource::new(&mesh);
        let depth = 0.5;
        let tip = -out * depth;
        let mut groove = Aabb3 {
            min: Point3::new(-1.0, f64::INFINITY, f64::INFINITY),
            max: Point3::new(1.0, f64::NEG_INFINITY, f64::NEG_INFINITY),
        };
        for p in [tip, Point3::ZERO]
            .map(|p| [p + across, p - across])
            .as_flattened()
        {
            groove.min = groove.min.min(*p);
            groove.max = groove.max.max(*p);
        }
        let groove = RemovalVolume::new(
            groove.expanded(0.05),
            vec![RemovalPlane {
                at: tip - out * 0.05,
                normal: -axis,
            }],
        )
        .unwrap();
        let removal = RemovalVolumes::new(vec![groove]);
        let tool = assembly(
            Cutter::new(CutterShape::Flat { diameter: 2.0 }, 6.0).unwrap(),
            20.0,
            2.0,
        );
        let cutting = prepare_assembly(&tool).unwrap().cutting;
        let from = ToolPose { tip, axis };
        let reserve = 0.01;
        let withdrawn = tip + out * 10.47;
        for solid in &cutting {
            // One chord runs out of cells. Its pieces are certified clear.
            let single = blocked(
                &source,
                &removal,
                &PlacedTool::new(from),
                solid,
                withdrawn - tip,
                reserve,
            );
            assert!(matches!(single, Some(Blockage::Unresolved)));
            assert!(chord_clear(
                &source, &removal, solid, from, withdrawn, reserve
            ));
            // Moving sideways under the top face cuts unauthorized
            // material. The pieces still refuse it.
            let sideways = tip + across * 10.47;
            assert!(!chord_clear(
                &source, &removal, solid, from, sideways, reserve
            ));
        }
    }
}
