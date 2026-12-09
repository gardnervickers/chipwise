mod support;

use chipwise_contact::{ClearanceScene, DistanceSource, ObstacleKind, ToolPose, clearance, gouge};
use chipwise_geom::{
    Bvh, Containment, FaceId, MeshBuildOptions, Point2, Point3, SurfaceHint, TriMesh, Unit3,
};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, CylinderChart, DexelStock, Grid2, StockBlank, StockView, measure,
};
use std::f64::consts::PI;
use support::*;

#[test]
fn partly_machined_prism() {
    let h = 0.1;
    let bound = h / 2.0_f64.sqrt() + h * 2.0_f64.sqrt() / 2.0 + 0.009;
    let stock = prism(h);
    for z in [4.4, 6.4, 7.3] {
        let section = stock
            .section(&xy(z), Some(rect(q(2.0, 2.0), q(13.0, 12.0))), h * 0.5)
            .unwrap();
        let component = &section.region.components()[0];
        assert_eq!(component.holes.len(), 1);
        let hole = &component.holes[0];
        assert!(component.outer.is_ccw() && !hole.is_ccw());
        check(hole.signed_area().abs(), 60.0 + PI, 36.0 * bound);
        check(hole.bounds().min.x, 3.0, bound);
        check(hole.bounds().max.y, 11.0, bound);
        assert_eq!(
            section.region.contains(q(3.2, 3.2), 0.0),
            Containment::Inside
        );
        assert_eq!(
            section.region.contains(q(3.55, 3.55), 0.0),
            Containment::Outside
        );
    }
    let floor = stock
        .section(&xy(3.7), Some(rect(q(2.0, 2.0), q(13.0, 12.0))), h)
        .unwrap();
    assert!(floor.region.components()[0].holes.is_empty());
    for d in [0.35, 0.85, 1.45] {
        let radius = (3.0_f64 * d - d * d).sqrt();
        let section = stock
            .section(
                &xy(5.0 + d),
                Some(rect(q(17.0, 2.5), q(20.0, 7.5))),
                h * 0.5,
            )
            .unwrap();
        assert_eq!(section.region.components().len(), 2);
        let parts = section.region.components();
        let lower = parts
            .iter()
            .map(|c| c.outer.bounds().max.y)
            .fold(f64::INFINITY, f64::min);
        let upper = parts
            .iter()
            .map(|c| c.outer.bounds().min.y)
            .fold(f64::NEG_INFINITY, f64::max);
        check(upper - lower, 2.0 * radius, 2.0 * bound);
    }

    let side = plane(p(7.0, 0.0, 0.0), Unit3::Y, Unit3::Z);
    let section = stock.section(&side, None, h * 0.5).unwrap();
    assert_eq!(
        section.region.contains(q(7.0, 4.35), 0.0),
        Containment::Outside
    );
    assert_eq!(
        section.region.contains(q(7.0, 3.85), 0.0),
        Containment::Inside
    );

    let (normal, y) = tilted();
    let base = p(16.0, 12.0, 5.0);
    let frame = plane(base, Unit3::X, axis(y));
    let section = stock
        .section(
            &plane(base + normal.get() * 0.5, Unit3::X, axis(y)),
            Some(rect(q(1.0, -3.5), q(6.0, 3.5))),
            h * 0.5,
        )
        .unwrap();
    assert_eq!(
        section.region.contains(q(4.0, 0.0), 0.0),
        Containment::Outside
    );
    assert_eq!(
        section.region.contains(q(4.0, 3.0), 0.0),
        Containment::Inside
    );
    let heights = stock
        .heightfield(
            &frame,
            Grid2::new(rect(q(3.9, -0.1), q(4.1, 0.1)), [1, 1]).unwrap(),
        )
        .unwrap();
    check(heights.heights_mm[0].unwrap(), 0.0, bound);

    let height = |x, y| {
        stock
            .heightfield(
                &xy(0.0),
                Grid2::new(rect(q(x - 0.01, y - 0.01), q(x + 0.01, y + 0.01)), [1, 1]).unwrap(),
            )
            .unwrap()
            .heights_mm[0]
            .unwrap()
    };
    check(height(7.0, 7.0), 4.0, bound);
    for dy in [0.0, 0.45, 0.9, 1.2] {
        check(
            height(19.0, 5.0 + dy),
            6.5 - (2.25_f64 - dy * dy).sqrt(),
            bound,
        );
    }
    let second = ball(0.5, 1.2);
    let grid = Grid2::new(rect(q(6.975, 3.225), q(7.025, 7.025)), [1, 76]).unwrap();
    let drop = measure::drop_field(&stock, &xy(0.0), grid, second.cutter().profile(), 0.1).unwrap();
    check(drop.tip_heights_mm[75].unwrap(), 4.1, bound);
    let d = grid.center(0, 0).unwrap().y - 3.0;
    check(
        drop.tip_heights_mm[0].unwrap(),
        7.5 + (0.6_f64.powi(2) - d * d).sqrt(),
        bound,
    );
}

#[test]
fn rotary_groove_and_seam_straddling_flat() {
    let h = 0.15;
    let stock = rotary(h);
    let chart = |r| CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Z, r).unwrap();
    let on_groove =
        measure::cylinder_section(&stock, &chart(4.6), Some([-6.5, 6.5]), h * 0.6).unwrap();
    assert_eq!(on_groove.components.len(), 2);
    let mut groove = Vec::new();
    let mut holes = Vec::new();
    for component in &on_groove.components {
        for boundary in &component.boundaries {
            let start = boundary.points[0];
            let end = *boundary.points.last().unwrap();
            check(
                end.y - start.y,
                f64::from(boundary.winding) * chart(4.6).period(),
                1e-12,
            );
            if boundary.winding != 0 && start.x.abs() < 2.0 {
                for p in &boundary.points {
                    check(p.x.abs(), 1.0, h);
                }
                groove.push((start.x, boundary.winding));
            } else if boundary.winding == 0 {
                holes.push(boundary);
            }
        }
    }
    assert_eq!(groove.len(), 2);
    assert!(groove.iter().all(|(x, w)| x.signum() == -f64::from(*w)));
    assert_eq!(holes.len(), 1);
    check_rotary_flat(&chart(4.6), &holes[0].points, 0.0, true, h);

    // Chart Y's polar reference puts the same cut a quarter turn away
    // from the seam. The axial and lifted angular oracles stay identical.
    let shifted = CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Y, 4.6).unwrap();
    let shifted_section =
        measure::cylinder_section(&stock, &shifted, Some([-6.5, 6.5]), h * 0.6).unwrap();
    let loops: Vec<_> = shifted_section
        .components
        .iter()
        .flat_map(|component| &component.boundaries)
        .filter(|boundary| boundary.winding == 0)
        .collect();
    assert_eq!(loops.len(), 1);
    check_rotary_flat(&shifted, &loops[0].points, PI / 2.0, false, h);

    let bitmap = measure::cylinder_section_raster(&stock, &chart(4.6), [-6.5, 6.5], h).unwrap();
    let [nx, ny] = bitmap.grid.dimensions();
    for x in 0..nx {
        assert_eq!(bitmap.at(x, ny), bitmap.at(x, 0));
    }

    let below = measure::cylinder_section(&stock, &chart(3.0), None, h).unwrap();
    assert_eq!(below.components.len(), 1);
    assert_eq!(below.components[0].boundaries.len(), 2);
    assert!(
        below.components[0]
            .boundaries
            .iter()
            .all(|b| b.winding.abs() == 1)
    );
    let normal = plane(p(4.5, 0.0, 0.0), Unit3::Y, Unit3::Z);
    let section = stock.section(&normal, None, h * 0.5).unwrap();
    let cutoff = section.region.bounds().max.y;
    check(cutoff, 4.2, h);
    let cap = 25.0 * (4.2_f64 / 5.0).acos() - 4.2 * (25.0_f64 - 4.2 * 4.2).sqrt();
    check(section.region.area(), PI * 25.0 - cap, 3.0 * h * 5.0);
}

/// Signed residual of a union of swept, vertical flat-endmill capsules.
/// The distance to each horizontal row or connecting end arc is closed form.
fn flat_sweep_residual(point: Point3) -> f64 {
    let x = point.x;
    let y = point.y;
    let closest_row = ((y + 3.0) / 0.25).round().clamp(0.0, 24.0) * 0.25 - 3.0;
    let mut distance = (x - x.clamp(3.0, 5.5)).hypot(y - closest_row);
    for row in 0..24 {
        let lo = -3.0 + 0.25 * f64::from(row);
        let x_end = if row % 2 == 0 { 5.5 } else { 3.0 };
        distance = distance.min((x - x_end).hypot(y - y.clamp(lo, lo + 0.25)));
    }
    (4.2 - point.z).max(distance - 0.8)
}

fn check_rotary_flat(
    chart: &CylinderChart,
    points: &[Point2],
    pole_angle: f64,
    crosses_seam: bool,
    h: f64,
) {
    assert!(points.len() > 10);
    assert_eq!(points.first(), points.last());
    let period = chart.period();
    let radius = chart.radius();
    let es = h / 2.0_f64.sqrt();
    // Verify both ends of the flat in arc-length coordinates. Convert the
    // dexel error exactly through z = R cos(theta): the slope is appreciably
    // smaller than 1 near the flat, so a direct arc-length e_s would be wrong.
    let limit = |z: f64| radius * (z / radius).acos();
    let mut min_arc = f64::INFINITY;
    let mut max_arc = f64::NEG_INFINITY;
    let mut min_s = f64::INFINITY;
    let mut max_s = f64::NEG_INFINITY;
    let mut edge_count = [0; 2];
    for &point in points {
        let lifted = chart.lift(point).unwrap();
        let arc = (point.y - radius * pole_angle + period * 0.5).rem_euclid(period) - period * 0.5;
        min_arc = min_arc.min(arc);
        max_arc = max_arc.max(arc);
        min_s = min_s.min(point.y);
        max_s = max_s.max(point.y);
        let residual = flat_sweep_residual(lifted);
        assert!(
            residual.abs() <= es + 1e-5,
            "point {point:?} lifts to {lifted:?}: sweep residual {residual} > {es}"
        );
        if arc.abs() < limit(4.2 + es) - h {
            // Well away from the floor plane the only possible boundary
            // is one of the swept end arcs. Projection error can change
            // their radius by at most e_s, including the raster scallops.
            assert!(point.x < 3.0 || point.x > 5.5);
            edge_count[usize::from(point.x > 5.5)] += 1;
        }
    }
    // The 1-Lipschitz residual over each full chart segment is bounded by
    // the endpoint residual plus half a cell diagonal. Check the premise:
    // marching may join crossings in one cell, with at most sqrt(2)*pitch
    // chart distance in that cell (the cylinder lift is length preserving).
    for segment in points.windows(2) {
        assert!(segment[0].distance(segment[1]) <= 2.0_f64.sqrt() * h * 0.6 + 1e-5);
    }
    for end in [-min_arc, max_arc] {
        assert!(end >= limit(4.2 + es) - h * 0.6);
        assert!(end <= limit(4.2 - es) + 1e-5);
    }
    assert!(edge_count.into_iter().all(|n| n > 10));
    let crosses = (min_s / period).floor() < (max_s / period).floor();
    assert_eq!(crosses, crosses_seam);
}

fn box_mesh(min: Point3, max: Point3) -> TriMesh {
    let vertices = (0..8)
        .map(|i| {
            Point3::from_array(std::array::from_fn(|k| {
                if i & (1 << k) == 0 { min[k] } else { max[k] }
            }))
        })
        .collect();
    let triangles = vec![
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 6],
        [5, 7, 6],
        [0, 1, 4],
        [1, 5, 4],
        [2, 6, 3],
        [3, 6, 7],
        [0, 4, 2],
        [2, 4, 6],
        [1, 3, 5],
        [3, 7, 5],
    ];
    let faces = (0..6)
        .map(|i| chipwise_geom::FaceInfo {
            id: FaceId(i),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    TriMesh::new(
        vertices,
        triangles,
        (0..12).map(|i| FaceId(i / 2)).collect(),
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}

#[test]
fn rest_islands_are_connected_and_disappear_after_finishing() {
    let max = p(12.0, 8.0, 3.0);
    let part = box_mesh(Point3::ZERO, max);
    let stock = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, max + Point3::Z * 0.5)),
        settings(0.10),
    )
    .unwrap();
    let tool = table(&[("small", flat(0.5, 2.0))]);
    let block = |x, y, w, length| {
        let nodes = raster(
            p(x, y, 3.0),
            p(w, 0.0, 0.0),
            p(0.0, length, 0.0),
            (length / 0.25_f64).ceil() as usize,
        );
        path("area", "small", vec![lines(Unit3::Z, &nodes)])
    };
    let stock = commit(&stock, &block(2.0, -0.5, 4.0, 9.0), &tool);
    let stock = commit(&stock, &block(8.5, -0.5, 4.0, 9.0), &tool);
    let stock = commit(&stock, &block(-0.5, 2.5, 2.5, 6.0), &tool);
    let regions = measure::rest_regions(&stock, &part, 0.01).unwrap();
    assert_eq!(regions.len(), 2);
    check(regions[0].volume_mm3, 1.5 * 2.0 * 0.5, 0.25);
    check(regions[1].volume_mm3, 1.5 * 8.0 * 0.5, 0.5);
    assert!(regions[0].bounds.max.y <= 2.2 && regions[0].bounds.max.x <= 1.7);
    assert!(regions[1].bounds.min.x >= 6.3 && regions[1].bounds.max.x <= 8.2);
    for region in regions {
        check(region.max_thickness_mm, 0.5, 0.10);
        check(region.mean_thickness_mm, 0.25, 0.08);
        assert_eq!(region.faces, vec![FaceId(1)]);
    }
    let finished = commit(&stock, &block(-0.5, -0.5, 13.0, 9.0), &tool);
    assert!(
        measure::rest_regions(&finished, &part, 0.01)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn local_mold_staircase_is_attributed_to_its_sloped_face() {
    let part = mold();
    let bvh = Bvh::new(&part);
    let stock = DexelStock::new(
        StockBlank::Box(bounds(p(24.0, -30.0, 26.0), p(34.0, -28.72, 35.0))),
        settings(0.1),
    )
    .unwrap();
    let tools = table(&[("rest", flat(0.12, 11.0))]);
    let stepdown = 1.0;
    let slope = 8.0_f64.to_radians().tan();
    let mut stock = stock;
    for row in 0..=12 {
        let y = -29.8 + 0.1 * f64::from(row);
        let wall_y = y - 0.12_f64;
        let z = bvh
            .ray_cast(p(29.0, wall_y, 36.0), -Unit3::Z, 20.0)
            .unwrap()
            .point
            .z;
        check(z, 35.0 - (wall_y + 30.0) / slope, 0.012);
        let z = (z / stepdown).ceil() * stepdown;
        stock = commit(
            &stock,
            &path(
                "mold rough level",
                "rest",
                vec![lines(Unit3::Z, &[p(23.8, y, z), p(34.2, y, z)])],
            ),
            &tools,
        );
    }
    let regions = measure::rest_regions(&stock, &part, 0.015).unwrap();
    assert!(!regions.is_empty());
    assert!(regions.iter().map(|r| r.volume_mm3).sum::<f64>() > 1.0);
    for region in regions {
        assert!(region.max_thickness_mm <= stepdown);
        assert_eq!(region.faces, vec![FaceId(1)]);
    }
}

#[test]
fn clearance_uses_native_sign_and_stock_boundary() {
    let stock = prism(0.15);
    let source = stock.distance_source().unwrap();
    assert!(!source.signed_distance_is_lipschitz());
    for (point, expected) in [(p(7.0, 7.0, 4.5), false), (p(7.0, 7.0, 3.5), true)] {
        assert_eq!(stock.occupied(point).unwrap().inside, expected);
        assert_eq!(source.contains(point), expected);
        let boundary = source.nearest_boundary(point).unwrap();
        check(boundary.point.distance(point), 0.5, 0.15 * 3.0_f64.sqrt());
    }
    let mut scene = ClearanceScene::new();
    scene
        .add_source("workpiece", ObstacleKind::Stock, source, 0.0, 0.0)
        .unwrap();
    let tool = flat(0.4, 0.5);
    let collide = ToolPose {
        tip: p(7.0, 7.0, 2.5),
        axis: Unit3::Z,
    };
    let clear = ToolPose {
        tip: p(7.0, 7.0, 4.5),
        axis: Unit3::Z,
    };
    let result = clearance(&scene, &tool, collide, 0.03).unwrap();
    assert!(result.min_margin < 0.0);
    assert_eq!(result.per_obstacle[0].obstacle_kind, ObstacleKind::Stock);
    let result = clearance(&scene, &tool, clear, 0.03).unwrap();
    assert!(result.min_margin > 0.0);
    assert!(!gouge(&scene, tool.cutter(), collide, 0.03).unwrap().gouging);
}

#[test]
fn analytic_sections_and_heights_match_uncut_dexels() {
    let a = p(-4.0, -3.0, -2.0);
    let b = p(4.0, 3.0, 2.0);
    let tilted = axis(p(0.25, 0.5, 1.0));
    for blank in [
        StockBlank::Box(bounds(a, b)),
        StockBlank::Cylinder {
            start: -tilted.get() * 3.0,
            end: tilted.get() * 3.0,
            radius: 3.0,
        },
    ] {
        let analytic = AnalyticStock::new(blank, 0.01).unwrap();
        let stock = DexelStock::from_analytic(&analytic, settings(0.1)).unwrap();
        let (x, y) = tilted.any_orthonormal_pair();
        for frame in [
            xy(0.0),
            plane(Point3::ZERO, x, y),
            plane(Point3::ZERO, Unit3::Z, Unit3::X),
        ] {
            let grid = Grid2::from_pitch(rect(q(-1.7, -1.7), q(1.7, 1.7)), 0.53).unwrap();
            let model = analytic.heightfield(&frame, grid).unwrap();
            let estimate = stock.heightfield(&frame, grid).unwrap();
            for (a, b) in model.heights_mm.iter().zip(&estimate.heights_mm) {
                check(a.unwrap(), b.unwrap(), 0.135);
            }
            let exact = analytic.section(&frame, None, 0.1).unwrap();
            let approx = stock.section(&frame, None, 0.1).unwrap();
            assert!((exact.region.area() - approx.region.area()).abs() < 1.25);
        }
        let sample = analytic.occupied(Point3::ZERO).unwrap();
        assert!(sample.inside);
        check(
            sample.distance_lower_bound_mm.unwrap(),
            if matches!(blank, StockBlank::Box(_)) {
                2.0
            } else {
                3.0
            },
            1e-12,
        );
        assert!(matches!(
            analytic.commit(
                &path("none", "none", vec![]),
                &Default::default(),
                CommitOptions::default()
            ),
            Err(chipwise_stockview::StockError::AnalyticCommit)
        ));
    }
    let analytic = AnalyticStock::new(
        StockBlank::Cylinder {
            start: p(-4.0, 0.0, 0.0),
            end: p(4.0, 0.0, 0.0),
            radius: 3.0,
        },
        0.005,
    )
    .unwrap();
    let chart = CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Z, 2.0).unwrap();
    let boundary_chart = CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Z, 3.0).unwrap();
    let boundary =
        measure::cylinder_section_raster(&analytic, &boundary_chart, [-4.0, 4.0], 0.13).unwrap();
    assert!(boundary.material.iter().all(|&material| material));
    let band = measure::cylinder_section(&analytic, &chart, None, 1.0).unwrap();
    assert_eq!(band.components.len(), 1);
    let band = &band.components[0];
    assert_eq!(band.boundaries[0].points[0], Point2::new(-4.0, 0.0));
    assert_eq!(band.boundaries[0].winding, -1);
    assert_eq!(band.boundaries[1].points[1], Point2::new(4.0, 4.0 * PI));
}

#[test]
fn analytic_cylinder_chart_finds_thin_seam_patch_and_oblique_intersection() {
    let stock = AnalyticStock::new(
        StockBlank::Box(bounds(p(0.01, -2.0, 0.95), p(0.02, 2.0, 2.0))),
        0.001,
    )
    .unwrap();
    let chart = CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Z, 1.0).unwrap();
    let material = measure::cylinder_section(&stock, &chart, None, 2.0).unwrap();
    assert_eq!(material.components.len(), 1);
    let boundary = &material.components[0].boundaries[0];
    assert_eq!(boundary.winding, 0);
    assert_eq!(boundary.points.first(), boundary.points.last());
    let bounds = chipwise_geom::Aabb2::from_points(&boundary.points);
    check(bounds.min.x, 0.01, 1e-12);
    check(bounds.max.x, 0.02, 1e-12);
    check(bounds.extent().y, 2.0 * 0.95_f64.acos(), 1e-12);
    assert!(bounds.min.y < chart.period() && bounds.max.y > chart.period());

    let blank = StockBlank::Cylinder {
        start: p(0.0, 0.0, -3.0),
        end: p(0.0, 0.0, 3.0),
        radius: 2.0,
    };
    let stock = AnalyticStock::new(blank, 0.001).unwrap();
    let chart = CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Z, 1.2).unwrap();
    let section = measure::cylinder_section(&stock, &chart, None, 0.5).unwrap();
    assert_eq!(section.components.len(), 1);
    let boundaries = &section.components[0].boundaries;
    assert_eq!([boundaries[0].winding, boundaries[1].winding], [-1, 1]);
    for boundary in boundaries {
        for point in &boundary.points {
            let p = chart.lift(*point).unwrap();
            check(p.x.hypot(p.y), 2.0, 1e-10);
        }
    }
}

/// A window of a grid is sampled at the whole grid's own points, so a field
/// read in pieces holds the heights of the field read at once, bit for bit.
#[test]
fn a_window_of_a_grid_holds_the_whole_fields_heights() {
    let stock = prism(0.2);
    let (normal, y) = tilted();
    let frames = [xy(0.0), plane(p(3.1, -0.7, 1.9), Unit3::X, axis(y))];
    assert!(normal.get().z < 1.0);
    for frame in frames {
        let grid = Grid2::from_pitch(rect(q(-1.37, -2.11), q(27.83, 17.29)), 0.173).unwrap();
        let whole = stock.heightfield(&frame, grid).unwrap();
        let [nx, ny] = grid.dimensions();
        let mut solid = 0;
        for (columns, rows) in [
            (0..nx, 0..ny),
            (5..23, 7..8),
            (nx - 9..nx, 0..ny),
            (17..18, 31..40),
            (64..96, 32..64),
        ] {
            let window = grid.window(columns.clone(), rows.clone()).unwrap();
            assert_eq!(window.dimensions(), [columns.len(), rows.len()]);
            let part = stock.heightfield(&frame, window).unwrap();
            for (r, row) in rows.clone().enumerate() {
                for (c, column) in columns.clone().enumerate() {
                    let bits = |at: Point2| [at.x.to_bits(), at.y.to_bits()];
                    assert_eq!(
                        bits(window.center(c, r).unwrap()),
                        bits(grid.center(column, row).unwrap())
                    );
                    let (here, there) = (
                        part.heights_mm[c + columns.len() * r],
                        whole.heights_mm[column + nx * row],
                    );
                    assert_eq!(here.map(f64::to_bits), there.map(f64::to_bits));
                    solid += usize::from(here.is_some());
                }
            }
            // A window of a window is a window of the grid.
            if columns.len() > 2 && rows.len() > 2 {
                let inner = window
                    .window(1..columns.len() - 1, 1..rows.len() - 1)
                    .unwrap();
                assert_eq!(
                    inner,
                    grid.window(
                        columns.start + 1..columns.end - 1,
                        rows.start + 1..rows.end - 1
                    )
                    .unwrap()
                );
            }
        }
        assert!(solid > 1000, "{solid} samples in stock");
        assert!(grid.window(0..nx + 1, 0..1).is_err());
        assert!(grid.window(3..3, 0..1).is_err());

        // The top is the greatest height of the field, and nothing else.
        let top = stock.top_height(&frame, grid).unwrap();
        let greatest = whole.heights_mm.iter().flatten().copied().reduce(f64::max);
        assert_eq!(top.map(f64::to_bits), greatest.map(f64::to_bits));
        assert!(top.is_some());
    }
    let off = Grid2::new(rect(q(100.0, 100.0), q(101.0, 101.0)), [4, 4]).unwrap();
    assert_eq!(stock.top_height(&xy(0.0), off).unwrap(), None);
}
