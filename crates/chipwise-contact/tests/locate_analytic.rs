//! Axial locate against independent, hand-derived feature cases.

mod locate_support;

use chipwise_contact::{ContactFeature, LocateQuery, Locator, locate::Contact};
use chipwise_cutter::{Cutter, CutterShape, SegmentRole};
use chipwise_geom::{Bvh, Point3, TriMesh, Unit3, Vec3, glam::DQuat, tolerance::ToleranceBudget};
use locate_support::{LENGTH, TAPER, cases, mesh};

const Z: f64 = 7.0;
const EXACT: f64 = 1e-9;

fn locate(cutter: &Cutter, mesh: &TriMesh, allowance: f64) -> Contact {
    let budget = ToleranceBudget::finishing();
    let bvh = Bvh::new(mesh);
    let locator = Locator::new(&bvh, cutter, allowance, &budget).unwrap();
    let result = locator
        .locate(&LocateQuery::axial(Point3::ZERO, Unit3::Z, -200.0, 200.0))
        .unwrap();
    assert!(result.touched, "{:?}", cutter.shape());
    assert_eq!(result.triangle, Some(0));
    assert!(result.band_index.is_some());
    assert_eq!(result.tip, Point3::new(0.0, 0.0, result.t));
    result
}

fn expect_t(contact: Contact, height: f64, tolerance: f64, label: &str) {
    assert!(
        (contact.t - height).abs() <= tolerance,
        "{label}: expected {height:.12} mm, got {contact:?}"
    );
}

fn vertex(r: f64) -> TriMesh {
    mesh(vec![Point3::new(r, 0.0, Z)], vec![[0, 0, 0]])
}

fn edge(y: f64, slope: f64) -> TriMesh {
    edge_segment([-12.0, 12.0], y, slope, Z)
}

fn edge_segment(xs: [f64; 2], offset: f64, slope: f64, z: f64) -> TriMesh {
    mesh(
        xs.map(|x| Point3::new(x, offset, z + slope * x)).to_vec(),
        vec![[0, 1, 1]],
    )
}

fn facet(slope: f64) -> TriMesh {
    mesh(
        vec![
            Point3::new(-20.0, -20.0, Z - 20.0 * slope),
            Point3::new(20.0, -20.0, Z + 20.0 * slope),
            Point3::new(0.0, 36.0, Z),
        ],
        vec![[0, 1, 2]],
    )
}

#[test]
fn every_cutter_at_vertices_and_exact_band_boundaries() {
    for case in cases() {
        for r in case.radii {
            let result = locate(&case.cutter, &vertex(r), 0.0);
            assert_eq!(result.feature, ContactFeature::Vertex(0), "{}", case.name);
            assert_eq!(result.cc_point, Point3::new(r, 0.0, Z), "{}", case.name);
            assert_eq!(result.cc_normal, None, "{}", case.name);
            expect_t(result, Z - (case.height)(r), EXACT, case.name);
        }
    }
}

#[test]
fn every_cutter_at_horizontal_and_sloped_edges_and_facets() {
    for case in cases() {
        let middle_radius = case.radii[case.radii.len() / 2];
        let result = locate(&case.cutter, &edge(middle_radius, 0.0), 0.0);
        assert_eq!(
            result.feature,
            ContactFeature::Edge([0, 1]),
            "{}",
            case.name
        );
        expect_t(
            result,
            Z - (case.height)(middle_radius),
            case.tolerance,
            case.name,
        );
        for slope in [0.0, 0.4, 1.0, 2.0, 6.0] {
            let expected = Z + (case.support)(slope);
            let result = locate(&case.cutter, &edge(0.0, slope), 0.0);
            assert_eq!(
                result.feature,
                ContactFeature::Edge([0, 1]),
                "{}",
                case.name
            );
            expect_t(result, expected, case.tolerance, case.name);

            let result = locate(&case.cutter, &facet(slope), 0.0);
            assert_eq!(result.feature, ContactFeature::Facet, "{}", case.name);
            assert!(
                (result.cc_point.z - (Z + slope * result.cc_point.x)).abs() < EXACT,
                "{}: {result:?}",
                case.name,
            );
            let normal = Unit3::new(Point3::new(-slope, 0.0, 1.0)).unwrap();
            assert!(result.cc_normal.unwrap().angle_to(&normal) < EXACT);
            expect_t(result, expected, EXACT, case.name);
        }
    }
}

#[test]
fn tilted_offset_ball_keeps_the_highest_witness_after_a_lower_hit() {
    let cutter = Cutter::new(CutterShape::Ball { diameter: 4.0 }, LENGTH).unwrap();
    let allowance = 0.015;
    let rotation = DQuat::from_rotation_y(0.37);
    let axis = Unit3::new(rotation * Vec3::Z).unwrap();
    let guide = Point3::new(-2.7, 1.2, 5.5);
    let at = |point| guide + rotation * point;
    let vertices = [
        Point3::new(0.0, 0.0, 1.0),
        Point3::new(1.8, 0.0, 1.2),
        Point3::new(1.8, 0.0, 2.2),
    ];
    // Both outer vertices are higher than the axial hit, but the first
    // lies beyond the sphere at that height. The last lands above it.
    let part = mesh(
        vertices.map(at).to_vec(),
        vec![[0, 0, 0], [1, 1, 1], [2, 2, 2]],
    );
    let bvh = Bvh::new(&part);
    let locator = Locator::new(&bvh, &cutter, allowance, &ToleranceBudget::finishing()).unwrap();
    let contact = locator
        .locate(&LocateQuery::axial(guide, axis, 0.0, 9.0))
        .unwrap();
    let radius = 2.0 + allowance;
    let height = 2.2 - 2.0 + (radius * radius - 1.8_f64.powi(2)).sqrt();
    expect_t(contact, height, EXACT, "retained offset sphere witness");
    assert_eq!(contact.triangle, Some(2));
    assert_eq!(contact.feature, ContactFeature::Vertex(2));
    assert!(contact.cc_point.distance(at(vertices[2])) <= EXACT);
}

#[test]
fn off_axis_sloped_edges_hit_the_interiors_of_sphere_cone_and_torus() {
    let locate_edge = |shape, offset, slope| {
        let cutter = Cutter::new(shape, LENGTH).unwrap();
        let result = locate(&cutter, &edge(offset, slope), 0.0);
        assert_eq!(result.feature, ContactFeature::Edge([0, 1]));
        result
    };

    let (offset, slope) = (1.25_f64, 1.7_f64);
    let chord = (9.0 - offset * offset).sqrt();
    let ball = locate_edge(CutterShape::Ball { diameter: 6.0 }, offset, slope);
    expect_t(
        ball,
        Z + chord * slope.hypot(1.0) - 3.0,
        EXACT,
        "ball chord",
    );
    expect_tool_normal(ball, ball.cc_point - ball.tip - 3.0 * Vec3::Z, EXACT);

    let (offset, slope) = (1.2_f64, 0.65_f64);
    let drill = locate_edge(
        CutterShape::Drill {
            diameter: 6.0,
            point_angle: std::f64::consts::FRAC_PI_2,
        },
        offset,
        slope,
    );
    expect_t(
        drill,
        Z - offset * (1.0 - slope * slope).sqrt(),
        EXACT,
        "drill hyperbola",
    );
    let radial = (drill.cc_point - drill.tip).with_z(0.0).normalize();
    expect_tool_normal(drill, radial - Vec3::Z, EXACT);

    // Prescribe a tangent at x = 1.2 and y = 2.4. A rising circular
    // corner is convex in radius, so its tangent is a global minimizer.
    let (x, offset) = (1.2_f64, 2.4_f64);
    let r = x.hypot(offset);
    let chord = (1.0 - (r - 2.0).powi(2)).sqrt();
    let slope = (r - 2.0) / chord * x / r;
    let bull = locate_edge(
        CutterShape::Bull {
            diameter: 6.0,
            corner_radius: 1.0,
        },
        offset,
        slope,
    );
    expect_t(bull, Z + slope * x - (1.0 - chord), 1e-6, "bull tangent");
    expect_tool_normal(
        bull,
        (r - 2.0) * Vec3::new(x / r, offset / r, 0.0) - chord * Vec3::Z,
        1e-6,
    );
}

fn expect_tool_normal(contact: Contact, expected: Vec3, tolerance: f64) {
    let expected = Unit3::new(expected).unwrap();
    assert!(
        contact
            .tool_normal
            .is_some_and(|normal| normal.angle_to(&expected) <= tolerance),
        "expected {expected:?}, got {contact:?}",
    );
}

#[test]
fn offset_ball_normal_is_rotated_into_the_part_frame_without_a_mesh_normal() {
    let axis = Unit3::new(Vec3::new(0.2, 0.4, 1.0)).unwrap();
    let radial = axis.any_orthonormal_pair().0.get();
    let outward = -0.8 * axis.get() + 0.6 * radial;
    let guide = Vec3::new(10.0, -3.0, 2.0);
    let allowance = 0.2;
    let cutter = Cutter::new(CutterShape::Ball { diameter: 6.0 }, LENGTH).unwrap();
    for direction in [axis.get(), (axis.get() + 0.2 * radial).normalize()] {
        let witness = guide + 2.0 * direction + 3.0 * axis.get() + (3.0 + allowance) * outward;
        let mesh = mesh(vec![witness], vec![[0, 0, 0]]);
        let bvh = Bvh::new(&mesh);
        let locator =
            Locator::new(&bvh, &cutter, allowance, &ToleranceBudget::finishing()).unwrap();
        let query = LocateQuery::new(guide, axis.get(), direction, -10.0, 10.0).unwrap();
        let hit = locator.locate(&query).unwrap();
        assert_eq!(hit.feature, ContactFeature::Vertex(0));
        assert_eq!(hit.cc_normal, None);
        expect_t(hit, 2.0, EXACT, "offset ball");
        expect_tool_normal(hit, outward, EXACT);
    }
}

#[test]
fn flat_face_and_implicit_top_cap_have_opposite_outward_normals() {
    let cutter = Cutter::new(CutterShape::Flat { diameter: 6.0 }, LENGTH).unwrap();
    expect_tool_normal(locate(&cutter, &facet(0.0), 0.0), Vec3::NEG_Z, EXACT);
    let specimen = vertex(0.0);
    let bvh = Bvh::new(&specimen);
    let locator = Locator::new(&bvh, &cutter, 0.0, &ToleranceBudget::finishing()).unwrap();
    let query = LocateQuery::new(Vec3::ZERO, Vec3::Z, Vec3::NEG_Z, -20.0, 20.0).unwrap();
    let hit = locator.locate(&query).unwrap();
    assert_eq!(hit.band_index, None);
    expect_tool_normal(hit, Vec3::Z, EXACT);
}

#[test]
fn off_axis_gentle_and_steep_edges_cover_each_cutter() {
    const LOW_Z: f64 = -3.5;
    const GENTLE: f64 = 0.35;
    const STEEP: f64 = 4.0;

    for case in cases() {
        let check_segment = |xs, offset, slope, z, support, tolerance| {
            let mesh = edge_segment(xs, offset, slope, z);
            let contact = locate(&case.cutter, &mesh, 0.0);
            let label = format!("{} at y={offset}, slope={slope}, Z={z}", case.name);
            assert_eq!(contact.feature, ContactFeature::Edge([0, 1]), "{label}");
            expect_t(contact, z + support, tolerance, &label);
            contact
        };
        let check = |offset, slope, z, support, tolerance| {
            check_segment([-12.0, 12.0], offset, slope, z, support, tolerance)
        };
        // The right crossing of the radius-r rim maximizes Z on the rim.
        let rim = |offset: f64, slope: f64, z: f64, r: f64, height: f64| {
            let x = (r * r - offset * offset).sqrt();
            let contact = check(offset, slope, z, slope * x - height, EXACT);
            assert!(
                (contact.cc_point.x - x).abs() <= EXACT,
                "{}: {contact:?}",
                case.name
            );
        };
        // A vertical plane at offset y cuts the 3 mm sphere in a
        // circle of radius sqrt(9-y²), centered at tool Z = 3.
        let sphere = |offset: f64, slope: f64, z: f64| {
            let chord = (9.0 - offset * offset).sqrt();
            check(offset, slope, z, chord * slope.hypot(1.0) - 3.0, EXACT)
        };

        match case.cutter.shape() {
            CutterShape::Flat { .. } | CutterShape::Dovetail { .. } | CutterShape::TSlot { .. } => {
                // The axial shadow starts on the flat face for the
                // entire head. Both sloped lines maximize at its rim.
                rim(0.8, GENTLE, Z, 3.0, 0.0);
                rim(1.45, STEEP, LOW_Z, 3.0, 0.0);
            }
            CutterShape::Chamfer { .. }
            | CutterShape::TaperedFlat { .. }
            | CutterShape::Drill { .. } => {
                let (tip_r, rate, outer_r, outer_z, offset, slope) = match case.cutter.shape() {
                    CutterShape::Chamfer { .. } => (1.0, 1.0_f64, 3.0, 2.0, 0.9, 0.5),
                    CutterShape::TaperedFlat { .. } => (1.0, 2.0, 4.5, 7.0, 0.99, 0.8),
                    _ => (0.0, 1.0, 3.0, 3.0, 1.1, GENTLE),
                };
                // Minimize rate*sqrt(x²+y²) - slope*x on the cone.
                // The chosen stationary radii are strictly within
                // each taper. When slope > rate, t increases to the rim.
                let support = rate * tip_r - offset * (rate * rate - slope * slope).sqrt();
                check(offset, slope, Z, support, EXACT);
                rim(1.45, STEEP, LOW_Z, outer_r, outer_z);
            }
            CutterShape::TaperedBall { .. } => {
                assert_eq!(sphere(0.75, GENTLE, Z).band_index, Some(0));
                // The 1:2 cone is tangent to the nose. Its height is
                // 2r + 3 - 3sqrt(5). This line's stationary radius
                // is about 3.44 mm, above the join and inside the cone.
                let (offset, slope) = (1.5, 1.8_f64);
                let support = 3.0 * 5.0_f64.sqrt() - 3.0 - offset * (4.0 - slope * slope).sqrt();
                assert_eq!(
                    check(offset, slope, LOW_Z, support, EXACT).band_index,
                    Some(1)
                );
                let outer_r = (4.0 + 3.0 * 5.0_f64.sqrt()) / 2.0;
                rim(1.2, STEEP, LOW_Z, outer_r, 7.0);
            }
            CutterShape::Ball { .. } | CutterShape::Lollipop { .. } => {
                sphere(0.75, GENTLE, Z);
                sphere(1.45, STEEP, LOW_Z);
                // The projected line is tangent to the 3 mm rim.
                // Its entire intersection with the head is at x = 0.
                rim(3.0, STEEP, LOW_Z, 3.0, 3.0);
            }
            CutterShape::Barrel { .. } => {
                // At the 2 mm disc rim the rising flank already has
                // dh/dx = (4/3) * sqrt(4 - y²)/2 > the gentle slope.
                rim(0.9, GENTLE, Z, 2.0, 0.0);
                // Prescribe tangency to h(r) = 3 - sqrt(25 - (r+2)²).
                // Its increasing, convex continuation out of the disc
                // gives a global supporting tangent along the edge.
                let (r, offset) = (2.85_f64, 1.1_f64);
                let x = (r * r - offset * offset).sqrt();
                let chord = (25.0 - (r + 2.0).powi(2)).sqrt();
                let slope = (r + 2.0) / chord * x / r;
                check(
                    offset,
                    slope,
                    LOW_Z,
                    slope * x - (3.0 - chord),
                    case.tolerance,
                );
            }
            CutterShape::Bull { .. } => {
                // Keep both tangencies in the 1 mm circular blend.
                // The increasing, convex circular height composed
                // with the projected radius has a supporting tangent.
                for (r, offset, z) in [(2.25_f64, 1.1_f64, Z), (2.97, 0.9, LOW_Z)] {
                    let x = (r * r - offset * offset).sqrt();
                    let chord = (1.0 - (r - 2.0).powi(2)).sqrt();
                    let slope = (r - 2.0) / chord * x / r;
                    check(offset, slope, z, slope * x - (1.0 - chord), case.tolerance);
                }
                rim(3.0, STEEP, LOW_Z, 3.0, 1.0);
            }
            CutterShape::Generic(_) => {
                // The inner circle lies above the secant h = 2(r-0.5).
                // Along the gentle edge (y=0.3), this lower bound rises
                // faster than the line for all r >= 0.5. Along the steep
                // edge the secant rises slower than the line, so the
                // maximum occurs at the outer knee. Both rims attain
                // the bounds at their specified radii.
                rim(0.3, GENTLE, Z, 0.5, 0.0);
                rim(0.4, STEEP, LOW_Z, 1.3, 1.6);

                // Prescribe an interior tangent to h(x) = sqrt(4-q²)
                // with q = 2.5-r. On x in [0, 0.3] at y=0.8,
                // h'' = (q/h)*y²/r³ - 4x²/(h³r²) stays positive.
                // The first term exceeds 1.4 and the second is below 0.5.
                let (x, offset) = (0.2_f64, 0.8_f64);
                let r = x.hypot(offset);
                let q = 2.5 - r;
                let h = (4.0 - q * q).sqrt();
                let slope = q / h * x / r;
                let contact =
                    check_segment([0.0, 0.3], offset, slope, Z, slope * x - h, case.tolerance);
                assert_eq!(contact.band_index, Some(1));
                // Height certification allows a small shift along the edge.
                let tool_point = contact.cc_point - contact.tip;
                let radial = tool_point.with_z(0.0);
                expect_tool_normal(contact, 2.5 * radial.normalize() - tool_point, EXACT);
            }
        }
    }
}

#[test]
fn off_axis_stationary_point_beyond_a_segment_leaves_a_vertex_contact() {
    let cutter = Cutter::new(
        CutterShape::TaperedBall {
            ball_diameter: 6.0,
            half_angle: TAPER.atan(),
            length: LENGTH,
        },
        LENGTH,
    )
    .unwrap();
    let (start, end, offset, slope, base_z) = (2.4_f64, 2.8_f64, 1.5_f64, 1.8_f64, -6.0);
    // The segment lies entirely over the cone. The unconstrained maximum
    // is at x = y*slope/sqrt(4-slope²), beyond the right endpoint.
    assert!(offset * slope / (4.0 - slope * slope).sqrt() > end);
    let r = end.hypot(offset);
    let height = 2.0 * r + 3.0 - 3.0 * 5.0_f64.sqrt();
    let result = locate(
        &cutter,
        &edge_segment([start, end], offset, slope, base_z),
        0.0,
    );
    assert_eq!(result.feature, ContactFeature::Vertex(1));
    assert_eq!(
        result.cc_point,
        Point3::new(end, offset, base_z + slope * end)
    );
    expect_t(
        result,
        base_z + slope * end - height,
        EXACT,
        "truncated cone edge",
    );
}

#[test]
fn allowance_moves_the_programmed_tip_by_the_plane_normal_offset() {
    let allowance = 0.2;
    for case in cases() {
        for slope in [0.0_f64, 0.4, 1.6, 5.0] {
            // The support of a Minkowski sum adds. A ball of radius s
            // supports the unnormalized plane normal (-a,0,1) by s*sqrt(1+a²).
            let expected = Z + (case.support)(slope) + allowance * slope.hypot(1.0);
            expect_t(
                locate(&case.cutter, &facet(slope), allowance),
                expected,
                EXACT,
                case.name,
            );
        }
    }
}

#[test]
fn contact_can_be_on_a_non_cutting_taper_or_partial_flute() {
    let taper = Cutter::new(
        CutterShape::TaperedFlat {
            tip_diameter: 2.0,
            half_angle: TAPER.atan(),
            length: 8.0,
        },
        3.0,
    )
    .unwrap();
    let cutting = locate(&taper, &vertex(2.0), 0.0);
    let non_cutting = locate(&taper, &vertex(3.0), 0.0);
    assert_eq!(cutting.role, SegmentRole::Cutting);
    assert_eq!(non_cutting.role, SegmentRole::NonCutting);
    expect_t(non_cutting, Z - 4.0, EXACT, "taper above flute");

    let partial = Cutter::new(
        CutterShape::TaperedBall {
            ball_diameter: 6.0,
            half_angle: TAPER.atan(),
            length: 8.0,
        },
        0.25,
    )
    .unwrap();
    let non_cutting_nose = locate(&partial, &vertex(2.0), 0.0);
    assert_eq!(non_cutting_nose.role, SegmentRole::NonCutting);
    expect_t(
        non_cutting_nose,
        Z - 3.0 + 5.0_f64.sqrt(),
        EXACT,
        "nose above flute",
    );
}
