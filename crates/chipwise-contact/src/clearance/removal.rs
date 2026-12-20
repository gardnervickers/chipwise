//! Clearance against the part with a cutting-only removal authorization.
//!
//! Classify bounded cells against the cutter, original part and authorization.
//! Discard a cell only with proof it cannot contain forbidden contact.
//! Unresolved cells fail closed. This does not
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
        Some(Blockage::Unresolved) => clear_in_pieces(source, removal, solid, from, end, reserve),
    }
}

// On long oblique sweeps one box hierarchy may run out of cells along
// travel. The swept volume is the union of consecutive shorter chords,
// each with the original reserve.
fn clear_in_pieces(
    source: &dyn DistanceSource,
    removal: &RemovalVolumes,
    solid: &Solid,
    from: ToolPose,
    end: Point3,
    reserve: f64,
) -> bool {
    let travel = end - from.tip;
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

enum Blockage {
    Inside(Point3),
    Unresolved,
}

/// For each face of a convex permission, either the whole swept cutter
/// or the current box must be on its inner side. Only the intersection
/// can contain a cut. Keep the original volume for point witnesses.
struct Candidate<'a> {
    volume: &'a RemovalVolume,
    bounds: Aabb3,
    remaining: Vec<Plane>,
}

// n·x <= limit with x relative to the initial tip, in cutter coordinates.
#[derive(Clone, Copy)]
struct Plane {
    n: Vec3,
    limit: f64,
}

fn to_tool(bounds: Aabb3, placed: &PlacedTool, pad: f64) -> Aabb3 {
    Aabb3::from_points((0..8).map(|corner| {
        placed.local(Point3::from_array(std::array::from_fn(|i| {
            if corner & (1 << i) == 0 {
                bounds.min[i]
            } else {
                bounds.max[i]
            }
        })))
    }))
    .expanded(pad)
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
    let scale = placed
        .tip()
        .abs()
        .max(region.min.abs())
        .max(region.max.abs())
        .max_element()
        + travel.length();
    let pad = solid.roundoff(scale);
    let travel = placed.local_vector(travel);
    let candidates: Vec<_> = removal
        .cells()
        .filter(|cell| cell.bounds().intersects(&region))
        .map(|volume| {
            let b = volume.bounds();
            // The part-frame enclosing box is part of the authorization. Its
            // projection is only a broad phase, retain all six faces.
            let caps = Vec3::AXES
                .into_iter()
                .flat_map(|n| [(b.min, -n), (b.max, n)]);
            let remaining = volume
                .planes()
                .iter()
                .map(|plane| (plane.at, plane.normal.get()))
                .chain(caps)
                .filter_map(|(at, normal)| {
                    let n = placed.local_vector(normal);
                    let limit = (at - placed.tip()).dot(normal)
                        - solid.roundoff(scale + at.abs().max_element());
                    let upper = travel.dot(n).max(0.) + solid.support(n).0 + reserve * n.length();
                    (!(upper.is_finite() && upper < limit)).then_some(Plane { n, limit })
                })
                .collect();
            Candidate {
                volume,
                bounds: to_tool(b, placed, pad),
                remaining,
            }
        })
        .collect();
    // The intersection is within both enclosures. Reapply the tool's
    // axial and radial extents after projecting the part-frame box.
    let mut region = to_tool(region, placed, pad);
    let tool = solid.bounds_at(Vec3::ZERO, Vec3::Z).expanded(reserve + pad);
    region.min = region.min.max(tool.min + travel.min(Vec3::ZERO));
    region.max = region.max.min(tool.max + travel.max(Vec3::ZERO));
    if !region.min.cmple(region.max).all() {
        return None;
    }
    // Only the portion of a widening cutter in this axial slab can
    // reach the part. Start the subdivision at that footprint.
    let low = region.min.z - travel.z.max(0.) - reserve - pad;
    let high = region.max.z - travel.z.min(0.) + reserve + pad;
    let radius = solid.slab_radius(low, high) + reserve + pad;
    for i in 0..2 {
        region.min[i] = region.min[i].max(travel[i].min(0.) - radius);
        region.max[i] = region.max[i].min(travel[i].max(0.) + radius);
    }
    if !region.min.cmple(region.max).all() {
        return None;
    }
    let envelope = candidates
        .iter()
        .map(|cell| {
            // Preserve axial cap positions when choosing subdivisions.
            // A projected part-frame box may be much taller than the bevel.
            let mut hint = cell.bounds;
            for plane in &cell.remaining {
                if plane.n.truncate().length() <= 128. * f64::EPSILON {
                    if plane.n.z > 0. {
                        hint.max.z = hint.max.z.min(plane.limit / plane.n.z);
                    } else if plane.n.z < 0. {
                        hint.min.z = hint.min.z.max(plane.limit / plane.n.z);
                    }
                }
            }
            hint
        })
        .reduce(|a, b| a.union(&b));
    Check {
        source,
        removal: &candidates,
        envelope,
        placed,
        solid,
        reserve,
        remaining: MAX_CELLS,
        world_axes_in_tool: Vec3::AXES.map(|axis| placed.local_vector(axis).abs()),
        travel,
        // The cross section controls long horizontal passes. A short sweep
        // is dominated by the tool footprint and needs compact boxes in
        // every direction to certify the nearby part boundary.
        split_weight: if travel.truncate().length() > 2.0 * solid.r_max {
            Vec3::ONE - travel.normalize_or_zero().abs() * 0.99
        } else {
            Vec3::ONE
        },
    }
    .blocked(region)
}

struct Check<'a> {
    source: &'a dyn DistanceSource,
    removal: &'a [Candidate<'a>],
    envelope: Option<Aabb3>,
    placed: &'a PlacedTool,
    solid: &'a Solid,
    reserve: f64,
    remaining: usize,
    world_axes_in_tool: [Vec3; 3],
    travel: Vec3,
    split_weight: Vec3,
}

// An oblique wall can cross a column's bounding sphere and have a
// triangle box overlapping the column despite a positive gap. Any
// separating direction is sufficient. Try the triangle normal and the
// projections of its edges in the plane normal to the column.
fn separated(vertices: [Point3; 3], bounds: Aabb3, pad: f64) -> bool {
    let [a, b, c] = vertices;
    let scale = a
        .abs()
        .max(b.abs())
        .max(c.abs())
        .max(bounds.min.abs())
        .max(bounds.max.abs())
        .max_element();
    let pad = pad + 128. * f64::EPSILON * (1. + scale);
    let apart = |direction: Vec3| {
        let Some(n) = direction.try_normalize() else {
            return false;
        };
        let delta = n.abs().dot(bounds.extent()) * 0.5 + pad;
        let dots = vertices.map(|v| (v - bounds.center()).dot(n));
        dots.iter().all(|d| *d > delta) || dots.iter().all(|d| *d < -delta)
    };
    Vec3::AXES.into_iter().any(apart)
        || apart((b - a).cross(c - a))
        || [b - a, c - b, a - c]
            .into_iter()
            .any(|edge| apart(edge.cross(Vec3::Z)))
}

impl Check<'_> {
    // The far side of a round cutter can cross a bevel's supporting
    // plane outside the cell. Bound only points common to the sweep
    // and the box. For any direction m, n.x = m.x + (n-m).x is bounded
    // above by the sum of their respective supports. Point m toward
    // this box while keeping the bevel slope. This choice only affects
    // tightness. Translation still uses both ends and the full reserve.
    fn covers_local_sweep(
        &self,
        plane: Plane,
        local: Vec3,
        half: Vec3,
        radial: chipwise_geom::Vec2,
    ) -> bool {
        let n = plane.n;
        let m = (radial * n.truncate().length()).extend(n.z);
        let upper = m.dot(self.travel).max(0.)
            + self.solid.support(m).0
            + self.reserve * m.length()
            + (n - m).dot(local)
            + (n - m).abs().dot(half);
        upper.is_finite() && upper < plane.limit
    }

    fn blocked(&mut self, bounds: Aabb3) -> Option<Blockage> {
        let local = bounds.center();
        let point = self.placed.part(local);
        let extent = bounds.extent();
        let radius = extent.length() / 2.0;

        let [x, y, z] = self.world_axes_in_tool;
        let local_half = extent * 0.5;
        let world_half = Vec3::new(x.dot(local_half), y.dot(local_half), z.dot(local_half));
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
        let roundoff = self.solid.roundoff(
            point.abs().max(self.placed.tip().abs()).max_element() + radius + self.travel.length(),
        );
        let z_min = z_middle - z_half - self.reserve - roundoff;
        let z_max = z_middle + z_half + self.reserve + roundoff;
        if z_min > self.solid.z_high
            || z_max < self.solid.z_low
            || closest_radius > self.solid.slab_radius(z_min, z_max) + self.reserve + roundoff
        {
            return None;
        }
        let world = Aabb3 {
            min: point - world_half,
            max: point + world_half,
        }
        .expanded(roundoff);
        // Once all faces involving the cutter axis are certified, the
        // remaining planes clip a column. Splitting along its length
        // repeats identical work on every layer. A near-transverse
        // normal guides subdivision only, never acceptance.
        let radial = (xy - t * ab).normalize_or_zero();
        let mut column = false;
        for cell in self.removal {
            if !cell.bounds.intersects(&bounds) {
                continue;
            }
            let mut covered = true;
            let axial_clear = cell.remaining.iter().all(|&p| {
                let center = p.n.dot(local);
                let delta = p.n.abs().dot(local_half);
                if center - delta > p.limit {
                    false
                } else if center + delta < p.limit {
                    true
                } else if p.n.z.abs() <= 128. * f64::EPSILON {
                    covered = false;
                    true
                } else {
                    self.covers_local_sweep(p, local, local_half, radial)
                }
            });
            if axial_clear {
                if covered {
                    return None;
                }
                column = true;
            }
        }
        // A connected box with no boundary in it has constant occupancy
        // on a closed solid. This proves long cells beside a wall where
        // the circumscribed ball would reach the part. An empty boundary
        // query alone also occurs deep inside solid material. On open
        // meshes winding can cross the threshold away from any triangle.
        if self.source.signed_distance_is_lipschitz()
            && let Some(bvh) = self.source.boundary_bvh()
            && (matches!(bvh.any_triangle_in_aabb(&world), Ok(false)) || {
                let mut candidates = Vec::new();
                bvh.triangles_in_aabb(&world, &mut candidates).is_ok()
                    && candidates.iter().all(|&t| {
                        bvh.mesh().triangle(t).is_some_and(|v| {
                            separated(v.map(|q| self.placed.local(q)), bounds, roundoff)
                        })
                    })
            })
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
                && !self.removal.iter().any(|cell| cell.volume.contains(point))
                && distance_to_part > 0.0
                && self.source.contains(point)
            {
                return Some(Blockage::Inside(point));
            }
        }
        let resolution = self.reserve / 16.0;
        if self.remaining == 0 || radius <= resolution {
            return Some(Blockage::Unresolved);
        }
        self.remaining -= 1;
        let mut weights = self.split_weight;
        // Overlapping cells need not agree on which axial faces
        // constrain a cut. Once transverse uncertainty is down to the
        // sweep reserve, let axial refinement compete again.
        if column && (extent * weights).truncate().max_element() > self.reserve.max(roundoff) {
            weights.z = 0.;
        }
        let axis = (extent * weights).max_position();
        // Isolate the exterior from the thin layer where a cut is allowed.
        // Pure midpoint splits can leave every box along a rim straddling
        // the same cap. Prefer a split one reserve inside the envelope if
        // it is in the middle half. Both children still need their own proof.
        let mut split = local[axis];
        if let Some(envelope) = self.envelope {
            let faces = [
                envelope.min[axis] + self.reserve,
                envelope.max[axis] - self.reserve,
            ];
            if let Some(face) = faces
                .into_iter()
                .find(|face| (face - split).abs() < extent[axis] * 0.25)
            {
                split = face;
            }
        }
        let mut first = bounds;
        first.max[axis] = split;
        let mut second = bounds;
        second.min[axis] = split;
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
                envelope: None,
                placed: &placed,
                solid: &cutting[0],
                reserve: 0.,
                remaining: 0,
                world_axes_in_tool: Vec3::AXES,
                travel: Vec3::Y * 6.,
                split_weight: Vec3::ONE,
            }
            .blocked(to_tool(bounds, &placed, 0.))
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
    fn recessed_bore_clears_at_each_azimuth_only_to_the_allowed_depth() {
        // A radius 2.5 opening at Z7, below a radius 4.5 counterbore.
        // Overlapping prisms model an annular bevel. Each outer face
        // requires radial projection + depth <= 3.57 mm. At the top,
        // the 45 degree tool reaches 2.2 + 0.25 + depth, independent
        // of its full diameter. The shank stays inside the upper bore.
        let part = crate::clearance::test_support::counterbored_hole();
        let mut scene = ClearanceScene::new();
        scene.add_part("bore", &part, 0., 0.).unwrap();
        let direction = |angle| {
            let (sin, cos) = chipwise_trig::sin_cos(angle);
            Vec3::new(cos, sin, 0.0)
        };
        for n in [48, 96] {
            let radial = |i: f64| direction(i * std::f64::consts::TAU / n as f64);
            let tangent = |i: f64| Vec3::Z.cross(radial(i));
            let plane = |v: Vec3, dist: f64| {
                let normal = Unit3::new(v).unwrap();
                RemovalPlane {
                    at: Vec3::Z * 7. + normal.get() * dist,
                    normal,
                }
            };
            let cells = (0..n)
                .map(|i| {
                    let i = i as f64;
                    let mid = radial(i + 0.5);
                    let a = mid * 2.5 + 7. * Vec3::Z;
                    RemovalVolume::new(
                        Aabb3 {
                            min: a - Vec3::new(2., 2., 1.15),
                            max: a + Vec3::new(2., 2., 0.055),
                        },
                        vec![
                            plane(-mid, -2.44),
                            plane(mid - Vec3::Z, 3.57 / std::f64::consts::SQRT_2),
                            plane(-tangent(i), 0.057),
                            plane(tangent(i + 1.), 0.057),
                        ],
                    )
                    .unwrap()
                })
                .collect();
            scene.set_authorized_removal(RemovalVolumes::new(cells));
            for diameter in [3.5, 4.0] {
                let tool = assembly(
                    Cutter::new(
                        CutterShape::Chamfer {
                            diameter,
                            tip_diameter: 0.5,
                            half_angle: std::f64::consts::FRAC_PI_4,
                        },
                        diameter * 0.5,
                    )
                    .unwrap(),
                    10.,
                    diameter,
                );
                for (depth, clear) in [(1.01, true), (1.4, false)] {
                    for i in [0, 1, 3, 6, 9] {
                        let angle = std::f64::consts::PI / 24. * (i as f64);
                        let tip = |v: f64| ToolPose {
                            tip: direction(v) * 2.2 + Vec3::Z * (7.0 - depth),
                            axis: Unit3::Z,
                        };
                        let path =
                            LinearMove::new(tip(angle - 0.055), tip(angle + 0.055), &tool).unwrap();
                        let check = swept_gouge(
                            &scene,
                            &tool,
                            &path,
                            SweepOptions {
                                tolerance: 0.1,
                                ..Default::default()
                            },
                        )
                        .unwrap();
                        assert_eq!(
                            matches!(check.status, SweepStatus::Clear),
                            clear,
                            "facets {n}, diameter {diameter}, depth {depth}, angle {angle}: {:?}",
                            check.status
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bevel_proof_keeps_the_chord_end_reserve_and_selection_limits() {
        // Machine a straight edge with the cutter along part X. In the
        // cutting frame the allowed wedge is x - z <= 1.5. The nominal
        // cone reaches 1.46, leaving 0.04 / sqrt(2) normal clearance.
        let part = box_mesh(Point3::new(-5., 0., -10.), Point3::new(0., 6., 10.));
        let source = MeshSource::new(&part);
        let allowed = RemovalVolumes::new(vec![
            RemovalVolume::new(
                Aabb3 {
                    min: Point3::new(-1.7, -0.1, -7.),
                    max: Point3::new(0.1, 1.7, 7.),
                },
                vec![RemovalPlane {
                    at: Point3::Y * 1.5,
                    normal: Unit3::new(Vec3::Y - Vec3::X).unwrap(),
                }],
            )
            .unwrap(),
        ]);
        let tool = assembly(
            Cutter::new(
                CutterShape::Chamfer {
                    diameter: 5.,
                    tip_diameter: 0.4,
                    half_angle: std::f64::consts::FRAC_PI_4,
                },
                4.,
            )
            .unwrap(),
            10.,
            5.,
        );
        let assembly = prepare_assembly(&tool).unwrap();
        let start = Point3::new(-1.56, -0.3, -2.);
        let end = start + Vec3::Z * 4.;
        let clear = |a, b, reserve| {
            chord_clear(
                &source,
                &allowed,
                &assembly.cutting[0],
                ToolPose {
                    tip: a,
                    axis: Unit3::X,
                },
                b,
                reserve,
            )
        };
        assert!(clear(start, end, 0.01));
        assert!(clear(end, start, 0.01));
        assert!(!clear(start, end, 0.05));
        assert!(!clear(start, end + Vec3::Y * 0.15, 0.01));
        assert!(!clear(start, end + Vec3::Z * 6., 0.01));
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
            // The supporting plane now certifies the original withdrawal
            // in one chord. Exercise the piecewise fallback independently.
            let single = blocked(
                &source,
                &removal,
                &PlacedTool::new(from),
                solid,
                withdrawn - tip,
                reserve,
            );
            assert!(single.is_none());
            assert!(clear_in_pieces(
                &source, &removal, solid, from, withdrawn, reserve
            ));
            assert!(chord_clear(
                &source, &removal, solid, from, withdrawn, reserve
            ));
            // Moving sideways under the top face cuts unauthorized
            // material. The pieces still refuse it.
            let sideways = tip + across * 10.47;
            assert!(!clear_in_pieces(
                &source, &removal, solid, from, sideways, reserve
            ));
            assert!(!chord_clear(
                &source, &removal, solid, from, sideways, reserve
            ));
        }
    }
}
