//! The drop map tests whether *some* contact exists on each face. A ball
//! can touch both flanks while bridging the inside of a valley. Look for
//! one sample of incoming material outside the requested finish which the
//! ball nose cannot reach, even with free orientation and arbitrary rows.
//! This diagnoses a tool limit. It does not measure the posted surface.

use super::{ChartGeometry, NextPlanInput, RotaryBandIntent, RotaryFinishIntent, WrapFrame};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_finding::{At, Body, Class, Finding, Frame, Severity, ToolPart, code};
use chipwise_geom::{Bvh, Containment, FaceId, Point3, Vec3};
use chipwise_stockview::StockView;

pub(super) fn check(
    input: &NextPlanInput<'_>,
    target: &RotaryFinishIntent,
    frame: &WrapFrame,
    cutter: &Cutter,
) -> Option<Finding> {
    let CutterShape::Ball { diameter } = *cutter.shape() else {
        return None;
    };
    // The spherical nose and cylindrical flute must enclose the whole sphere.
    if cutter.flute_length() < diameter {
        return None;
    }
    // A preceding operation may already have removed this stock. The
    // recorded view makes the result depend on that answer on warm edits.
    let scene = input.planning_geometry().ok()?;
    let incoming = input.chain.stock.unwrap_or(&scene.stock);
    let tol = scene.tolerance.total();
    let limit = target.ridge_mm + tol;
    let (face, point, distance) = witness(
        Scope {
            band: &target.band,
            frame,
            sector_mm: target.sector_mm,
        },
        &Bvh::new(&scene.part),
        incoming,
        diameter / 2.0,
        limit,
        tol,
        || input.cancellation().is_cancelled(),
    )?;
    let [x, y, z] = point.to_array();
    Some(Finding {
        op: Some(input.operation.id().into()),
        setup: Some(input.operation.setup().into()),
        face: Some(face.0 as usize),
        at: Some(At {
            frame: Frame::Part,
            xyz: point.to_array(),
        }),
        observed: Some(distance),
        limit: Some(limit),
        resolution: incoming.sampling_pitch(),
        tool_part: Some(ToolPart::Cutter),
        body: Some(Body::Part),
        detail: Some(format!(
            "Partial finish. The Ø{diameter} mm ball nose cannot fit at an incoming stock sample {distance:.3} mm above the selected surface (part X{x:.3} Y{y:.3} Z{z:.3} mm). Try a smaller ball mill and check the simulated stock."
        )),
        ..Finding::new(
            code::BALL_OBSTRUCTION,
            Class::Unreachable,
            Severity::Warning,
        )
    })
}

struct Scope<'a> {
    band: &'a RotaryBandIntent,
    frame: &'a WrapFrame,
    sector_mm: Option<[f64; 2]>,
}

impl Scope<'_> {
    fn contains(&self, point: Point3) -> bool {
        let frame = self.frame;
        let Ok(uv) = frame.chart().to_chart(point) else {
            return false;
        };
        let [lo, hi] = self.band.axial_mm;
        let turn = std::f64::consts::TAU * frame.radius();
        if uv.x < lo
            || uv.x > hi
            || self
                .sector_mm
                .is_some_and(|[start, sweep]| (uv.y - start).rem_euclid(turn) > sweep)
        {
            return false;
        }
        self.band.boundary.as_ref().is_none_or(|boundary| {
            let branch = frame
                .chart()
                .unwrap_near(uv, boundary.region.bounds().center());
            boundary.region.contains(branch, 0.) == Containment::Inside
        })
    }
}

fn witness(
    scope: Scope<'_>,
    part: &Bvh<'_>,
    incoming: &dyn StockView,
    radius: f64,
    limit: f64,
    tol: f64,
    canceled: impl Fn() -> bool,
) -> Option<(FaceId, Point3, f64)> {
    let mesh = part.mesh();
    // Look one tolerance beyond the finish band. Keep a full tolerance
    // available to the ball in the interference test as well.
    let height = limit + tol;
    if height >= radius - tol {
        return None;
    }
    // Bound both the number of surface sites and the total cone search.
    // Try deep samples first. Missing a narrow feature or running out of
    // work is inconclusive and must never be described as a reach limit.
    let ranges = || {
        scope
            .band
            .faces
            .iter()
            .flat_map(|&face| mesh.face_triangle_ranges(face).iter().cloned())
    };
    let stride = ranges()
        .map(|r| r.len())
        .sum::<usize>()
        .div_ceil(1024)
        .max(1);
    let mut sites = Vec::new();
    for tri in ranges().flatten().step_by(stride) {
        if canceled() {
            return None;
        }
        let [a, b, c] = mesh.triangle(tri)?;
        let centre = (a + b + c) / 3.;
        // A single facet can span the whole floor between two shoulders.
        // Also probe near each corner, just inside the triangle.
        let inset = |v: Point3| v.lerp(centre, (1.5 * height / v.distance(centre)).min(1.));
        for p in [centre, inset(a), inset(b), inset(c)] {
            if scope.contains(p) {
                sites.push((scope.frame.cylindrical(p).1, tri, p));
            }
        }
    }
    sites.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut budget = 8192;
    for (_, tri, p) in sites {
        if canceled() || budget == 0 {
            return None;
        }
        let Some(normal) = mesh.triangle_normal(tri) else {
            continue;
        };
        let q = p + height * normal.get();
        // A single clear placement rules out this obstruction. A failed
        // normal placement alone says nothing about an oblique approach.
        if part
            .closest_point(q + radius * normal.get(), radius - tol)
            .is_none()
        {
            continue;
        }
        let Some(nearest) = part.closest_point(q, 2. * height) else {
            continue;
        };
        let distance = nearest.distance;
        if distance <= limit
            || nearest.face != mesh.face_of()[tri as usize]
            || !scope.contains(nearest.point)
            || !scope.contains(q)
            || part.is_inside(q)
            || !incoming.occupied(q).is_ok_and(|s| s.inside)
        {
            continue;
        }
        let obstruction = Obstruction {
            part,
            q,
            radius,
            tol,
            distance,
        };
        if obstruction.proven(&mut budget, &canceled) {
            return Some((nearest.face, q, distance));
        }
    }
    None
}

struct Obstruction<'a> {
    part: &'a Bvh<'a>,
    q: Point3,
    radius: f64,
    tol: f64,
    distance: f64,
}

impl Obstruction<'_> {
    // A ball covering q has centre q + s*u, 0 <= s <= radius. Prove
    // that every such centre is too close to some point of the part.
    fn proven(&self, budget: &mut usize, canceled: &impl Fn() -> bool) -> bool {
        let pad = 256. * f64::EPSILON * (1. + self.q.abs().max_element() + self.radius);
        let exclusion = self.radius - self.tol - pad;
        // The part point nearest q already excludes the inner ball.
        let inner = exclusion - self.distance;
        if inner <= 0. {
            return false;
        }
        let mut cones = Vec::new();
        for x in [Vec3::X, -Vec3::X] {
            for y in [Vec3::Y, -Vec3::Y] {
                for z in [Vec3::Z, -Vec3::Z] {
                    cones.push([x, y, z]);
                }
            }
        }
        while let Some([a, b, c]) = cones.pop() {
            if *budget == 0 || canceled() {
                return false;
            }
            *budget -= 1;
            let centre = self.q + self.radius * (a + b + c).normalize();
            let Some(hit) = self.part.closest_point(centre, exclusion) else {
                return false;
            };
            let v = hit.point - self.q;
            // At the outer radius, |s*u - v| < exclusion requires a
            // positive lower bound on u.v. Normalizing a convex combination
            // of the three directions only increases that lower bound.
            // Distance squared is convex in s, so testing both ends covers
            // the whole shell within this cone with the same blocker.
            if [a, b, c].into_iter().all(|u| {
                [inner, self.radius]
                    .into_iter()
                    .all(|s| (s * u - v).length_squared() < exclusion * exclusion)
            }) {
                continue;
            }
            let [ab, bc, ca] = [a + b, b + c, c + a].map(Vec3::normalize);
            cones.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyse_step, engine::environment::part_mesh};
    use chipwise_geom::{Part, Rigid, glam::DQuat};

    #[test]
    fn only_diagnose_material_inside_the_requested_sector_band_and_boundary() {
        use crate::intent::RotaryBoundary;
        use chipwise_geom::{Point2, Unit3, plane2d::Region2};
        use chipwise_stockview::{AnalyticStock, StockBlank};
        let coupon = analyse_step(include_bytes!(
            "../../../../../cam/fixtures/coupons/rot-groove.step"
        ))
        .unwrap();
        let mesh = part_mesh(&coupon).unwrap();
        let part = Bvh::new(&mesh);
        let frame = WrapFrame::on_cylinder(Vec3::ZERO, Unit3::X, 4., Unit3::Z).unwrap();
        let mut band = RotaryBandIntent {
            faces: vec![FaceId(3)],
            across_axis: vec![],
            unreached: vec![],
            requested_axial_mm: [9.5, 14.5],
            axial_mm: [9.5, 14.5],
            radial_mm: [4., 4.],
            face_sector_rad: None,
            boundary: Some(RotaryBoundary {
                chains: vec![],
                region: Region2::rectangle(Point2::new(9.5, -2.), Point2::new(14.5, 2.)).unwrap(),
                around: false,
            }),
        };
        let detect = |band: &RotaryBandIntent, sector_mm, radius| {
            let stock = AnalyticStock::new(
                StockBlank::Cylinder {
                    start: Vec3::ZERO,
                    end: 24. * Vec3::X,
                    radius,
                },
                0.1,
            )
            .unwrap();
            witness(
                Scope {
                    band,
                    frame: &frame,
                    sector_mm,
                },
                &part,
                &stock,
                3.,
                0.11,
                0.1,
                || false,
            )
        };
        let seam = Some([4. * std::f64::consts::TAU - 1., 2.]);
        let (_, p, _) = detect(&band, seam, 6.).unwrap();
        assert!(p.z > 0. && p.y.abs() < 1.1);
        // Empty incoming material suppresses a limit on the very same model.
        assert!(detect(&band, seam, 4.05).is_none());
        // The chosen sector no longer intersects the boundary.
        assert!(detect(&band, Some([9., 4.]), 6.).is_none());
        band.axial_mm = [14.6, 17.];
        assert!(detect(&band, seam, 6.).is_none());

        // The only remaining material is at the seam of an unsplit groove.
        // The same ends (20° and 340°) can include or exclude the entire
        // obstruction. Keep the whole-face warning in the control.
        band.axial_mm = band.requested_axial_mm;
        band.boundary = None;
        let patch = AnalyticStock::new(
            StockBlank::Box(chipwise_geom::Aabb3 {
                min: Vec3::new(9.4, -1.1, 3.8),
                max: Vec3::new(14.6, 1.1, 4.5),
            }),
            0.1,
        )
        .unwrap();
        let limited = |sweep: Option<f64>| {
            let sector_mm = sweep.map(|degrees| {
                crate::intent::RotarySector {
                    start_rad: 20_f64.to_radians(),
                    sweep_rad: degrees.to_radians(),
                }
                .increasing(frame.radius())
            });
            witness(
                Scope {
                    band: &band,
                    frame: &frame,
                    sector_mm,
                },
                &part,
                &patch,
                3.,
                0.11,
                0.1,
                || false,
            )
        };
        assert!(limited(None).is_some());
        assert!(limited(Some(-40.)).is_some());
        assert!(limited(Some(320.)).is_none());
    }

    #[test]
    fn square_groove_has_a_known_fit_threshold_even_when_tilted() {
        // Diameter 12, with a 5 x 2 annular groove. For any ball centre
        // covering the sample, radius <= 7.2, distance to the nearer rim
        // <= hypot(2.5, 1.2) < 2.9 on the outside. Lower centres hit the
        // shoulders or floor. A radius 1.5 ball fits in the centre.
        let coupon = analyse_step(include_bytes!(
            "../../../../../cam/fixtures/coupons/rot-groove.step"
        ))
        .unwrap();
        let original = part_mesh(&coupon).unwrap();
        for rotation in [DQuat::IDENTITY, DQuat::from_rotation_y(0.63)] {
            let shift = Vec3::new(-17., 23., 10.);
            let pose = Rigid::<Part, Part>::from_rotation_translation(rotation, shift).unwrap();
            let mesh = original.transformed(&pose).unwrap();
            let part = Bvh::new(&mesh);
            let sample = |radius, height| {
                let q = shift + rotation * Point3::new(12., 0., 4. + height);
                Obstruction {
                    part: &part,
                    q,
                    radius,
                    tol: 0.1,
                    distance: part.closest_point(q, 2.).unwrap().distance,
                }
            };
            let mut budget = 8192;
            assert!(sample(3., 0.2).proven(&mut budget, &|| false));
            assert!(!sample(1.5, 0.2).proven(&mut budget, &|| false));
            assert!(!sample(3., 0.8).proven(&mut budget, &|| false));
            assert!(!sample(3., 0.2).proven(&mut 1, &|| false));
            assert!(!sample(3., 0.2).proven(&mut budget, &|| true));
        }
    }
}
