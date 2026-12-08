mod support;

use chipwise_contact::{LocateQuery, Locator};
use chipwise_geom::{
    Aabb2, Bvh, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, SurfaceHint, TriMesh, Unit3,
    tolerance::ToleranceBudget,
};
use chipwise_stockview::{DexelStock, RestRegion, StockBlank, measure};
use chipwise_toolpath::{Feed, MoveKind, Span};
use std::f64::consts::FRAC_PI_2;
use support::*;

const FLOOR: f64 = 3.0;
const TOP: f64 = 7.0;
const CORE: Aabb2 = Aabb2 {
    min: Point2::new(4.0, 4.0),
    max: Point2::new(16.0, 12.0),
};

fn pocket_part() -> TriMesh {
    let corners = [
        (q(16.0, 12.0), q(20.0, 16.0)),
        (q(4.0, 12.0), q(0.0, 16.0)),
        (q(4.0, 4.0), q(0.0, 0.0)),
        (q(16.0, 4.0), q(20.0, 0.0)),
    ];
    let mut vertices = Vec::new();
    let mut faces = Vec::new();
    let mut triangles = Vec::new();
    const CHORDS: usize = 64;
    let mut rings = Vec::new();
    for (corner, (core, outer)) in corners.into_iter().enumerate() {
        for step in 0..=CHORDS {
            let angle = FRAC_PI_2 * (corner as f64 + step as f64 / CHORDS as f64);
            let (sin, cos) = angle.sin_cos();
            let inner = core + q(cos, sin);
            let index = vertices.len() as u32;
            vertices.extend([
                inner.extend(FLOOR),
                inner.extend(TOP),
                outer.extend(TOP),
                outer.extend(0.0),
            ]);
            rings.push(index);
        }
    }
    let floor_centre = vertices.len() as u32;
    vertices.push(q(10.0, 8.0).extend(FLOOR));
    let base_centre = vertices.len() as u32;
    vertices.push(q(10.0, 8.0).extend(0.0));
    let mut triangle = |v: [u32; 3], face| {
        let [a, b, c] = v.map(|index| vertices[index as usize]);
        if (b - a).cross(c - a).length_squared() > 1e-20 {
            triangles.push(v);
            faces.push(FaceId(face));
        }
    };
    for (i, &a) in rings.iter().enumerate() {
        let b = rings[(i + 1) % rings.len()];
        let quadrant = (i / (CHORDS + 1)) as u32;
        let wall = if (i + 1) % (CHORDS + 1) == 0 {
            10 + quadrant
        } else {
            20 + quadrant
        };
        triangle([floor_centre, a, b], 2);
        triangle([a, a + 1, b + 1], wall);
        triangle([a, b + 1, b], wall);
        triangle([a + 1, a + 2, b + 2], 1);
        triangle([a + 1, b + 2, b + 1], 1);
        triangle([a + 2, a + 3, b + 3], 3);
        triangle([a + 2, b + 3, b + 2], 3);
        triangle([base_centre, b + 3, a + 3], 0);
    }
    let metadata = [0, 1, 2, 3, 10, 11, 12, 13, 20, 21, 22, 23]
        .into_iter()
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    TriMesh::new(
        vertices,
        triangles,
        faces,
        metadata,
        MeshBuildOptions::default(),
    )
    .unwrap()
}

fn sweep_boxes(stock: &DexelStock, areas: &[Aabb2], depth: f64, name: &str) -> DexelStock {
    let tools = table(&[("endmill", flat(1.0, 6.0))]);
    let mut moves = Vec::new();
    let mut prior: Option<Point3> = None;
    for &area in areas {
        let [min, max] = [area.min, area.max];
        let rows = ((max.y - min.y) / 0.4).ceil() as usize;
        let mut nodes = raster(
            min.extend(depth),
            p(max.x - min.x, 0.0, 0.0),
            p(0.0, max.y - min.y, 0.0),
            rows,
        );
        // Add the perimeter strokes so the rounded rectangle is the exact
        // swept footprint of the intended centre domain.
        let end = *nodes.last().unwrap();
        let x = if end.x == min.x { max.x } else { min.x };
        nodes.extend([
            p(x, max.y, depth),
            p(x, min.y, depth),
            p(end.x, min.y, depth),
            end,
        ]);
        let entry = nodes[0];
        let safe = entry.with_z(TOP + 1.0);
        if let Some(before) = prior {
            let retract = Point3::new(before.x, before.y, TOP + 1.0);
            for (a, b) in [(before, retract), (retract, safe)] {
                if a != b {
                    moves.push(movement(a, b, MoveKind::Rapid, 1000.0));
                }
            }
        }
        moves.push(movement(safe, entry, MoveKind::Plunge, 200.0));
        moves.extend(nodes.windows(2).map(|w| cut(w[0], w[1])));
        prior = nodes.last().copied();
    }
    commit(
        stock,
        &path(
            name,
            "endmill",
            vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
        ),
        &tools,
    )
}

fn footprint(p: Point2, area: Aabb2) -> f64 {
    p.distance(p.clamp(area.min, area.max))
}

#[test]
fn rounded_pocket_retains_corner_and_raised_floor_section_then_finishes() {
    let h = 0.05;
    let part = pocket_part();
    let stock = DexelStock::new(StockBlank::Box(part.bounds()), settings(h)).unwrap();
    let upper = [
        rect(q(6.5, 4.0), q(16.0, 12.0)),
        rect(q(4.0, 6.5), q(16.0, 12.0)),
    ];
    let lower = [
        rect(q(6.5, 4.0), q(16.0, 6.0)),
        rect(q(6.5, 6.0), q(9.0, 12.0)),
        rect(q(4.0, 6.5), q(6.5, 12.0)),
        rect(q(13.0, 4.0), q(16.0, 12.0)),
        rect(q(9.0, 10.0), q(13.0, 12.0)),
    ];
    let stock = sweep_boxes(&stock, &upper, 3.5, "rough pocket skip SW");
    let stock = sweep_boxes(&stock, &lower, FLOOR, "floor rough leave island");
    let tolerance = 0.04;
    let regions = measure::rest_regions(&stock, &part, tolerance).unwrap();
    assert_eq!(regions.len(), 2, "{regions:?}");
    let [corner, raised] = [&regions[0], &regions[1]];
    assert!(corner.bounds.max.x < 6.6 && corner.bounds.max.y < 6.6);
    assert!(corner.bounds.min.x < 3.2 && corner.bounds.min.y < 3.2);
    check(corner.bounds.max.z, TOP, 1e-9);
    assert_eq!(
        corner.faces,
        [FaceId(2), FaceId(11), FaceId(12), FaceId(22)]
    );
    assert_eq!(raised.faces, [FaceId(2)]);
    assert!(raised.bounds.min.x >= 9.9 && raised.bounds.max.x <= 12.1);
    assert!(raised.bounds.min.y >= 6.9 && raised.bounds.max.y <= 9.1);
    check(raised.bounds.max.z, 3.5, 1e-9);
    check(raised.max_thickness_mm, 0.5, h);
    check(raised.representative.z, 3.5 - 0.5 * h, h * 0.01);
    // Independently integrate the two residuals using their rounded rectangle
    // inequalities, eroding the pocket by the acceptance thickness.
    let step = 0.01;
    let mut oracle = [0.0; 2];
    let mut corner_depth: f64 = 0.0;
    for x in 0..1400 {
        for y in 0..1000 {
            let p = q(
                3.0 + (f64::from(x) + 0.5) * step,
                3.0 + (f64::from(y) + 0.5) * step,
            );
            let to_core = (CORE.min - p).max(p - CORE.max);
            let d = 1.0 - to_core.max(Point2::ZERO).length() - to_core.max_element().min(0.0);
            if d <= tolerance {
                continue;
            }
            if upper.iter().all(|&a| footprint(p, a) > 1.0) {
                oracle[0] += (TOP - FLOOR - tolerance) * step * step;
                corner_depth = corner_depth.max(d);
            } else if lower.iter().all(|&a| footprint(p, a) > 1.0) {
                oracle[1] += (3.5 - FLOOR - tolerance) * step * step;
            }
        }
    }
    // Each voxel-centre classification represents a cell; the footprint
    // discrepancy is concentrated on the two swept perimeter bands.
    check(corner.volume_mm3, oracle[0], 1.6);
    check(raised.volume_mm3, oracle[1], 0.25);
    check(corner.max_thickness_mm, corner_depth, 2.0 * h);
    let complete = sweep_boxes(&stock, &[CORE], FLOOR, "finish pocket and walls");
    assert!(
        measure::rest_regions(&complete, &part, tolerance)
            .unwrap()
            .is_empty()
    );
}

fn mold_rough(part: &TriMesh, h: f64, stepdown: f64) -> Vec<RestRegion> {
    let bvh = Bvh::new(part);
    let mill = flat(1.5, 18.0);
    // Enlarging the locate footprint by half an X sample covers the entire
    // interpolated tool reach between samples at the 3 mm machining diameter.
    let guard_mill = flat(1.75, 18.0);
    let locator = Locator::new(
        &bvh,
        guard_mill.cutter(),
        0.01,
        &ToleranceBudget::roughing(),
    )
    .unwrap();
    let blank = part.bounds();
    let stock = DexelStock::new(StockBlank::Box(blank), settings(h)).unwrap();
    let xs: Vec<_> = (0..=220).map(|i| -55.0 + 0.5 * f64::from(i)).collect();
    let ys: Vec<_> = (0..=80).map(|i| -40.0 + f64::from(i)).collect();
    let queries: Vec<_> = ys
        .iter()
        .flat_map(|&y| {
            xs.iter()
                .map(move |&x| LocateQuery::axial(p(x, y, 0.0), Unit3::Z, 18.0, 40.0))
        })
        .collect();
    let heights = locator.locate_batch(&queries);
    let heights: Vec<_> = heights.into_iter().map(|hit| hit.unwrap().tip.z).collect();
    let mut moves = Vec::new();
    let mut before = p(-56.0, -40.0, 37.0);
    for level in 1..=6 {
        let z = 35.0 - stepdown * f64::from(level);
        for (row, heights) in heights.chunks_exact(xs.len()).enumerate() {
            let mut first = 0;
            while first + 1 < xs.len() {
                if heights[first] > z || heights[first + 1] > z {
                    first += 1;
                    continue;
                }
                let mut last = first + 1;
                while last + 1 < xs.len() && heights[last + 1] <= z {
                    last += 1;
                }
                let a = p(xs[first], ys[row], z);
                let b = p(xs[last], ys[row], z);
                for (start, end, kind) in [
                    (before, before.with_z(37.0), MoveKind::Rapid),
                    (before.with_z(37.0), a.with_z(37.0), MoveKind::Rapid),
                    (a.with_z(37.0), a, MoveKind::Plunge),
                ] {
                    if start != end {
                        let mut m = movement(start, end, kind, 250.0);
                        if kind == MoveKind::Rapid {
                            m.feed = Feed::Rapid;
                        }
                        moves.push(m);
                    }
                }
                moves.push(cut(a, b));
                before = b;
                first = last + 1;
            }
        }
    }
    assert!(moves.len() > 200);
    let rough = commit(
        &stock,
        &path(
            "mold Z levels",
            "endmill",
            vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
        ),
        &table(&[("endmill", mill)]),
    );
    assert!(rough.last_commit().unwrap().removed_mm3 > 20_000.0);
    measure::rest_regions(&rough, part, 0.15).unwrap()
}

#[test]
fn coarse_z_level_roughing_of_full_mold_keeps_staircase_within_stepdown() {
    let part = mold();
    let h = 0.5;
    let stepdown = 2.5;
    let regions = mold_rough(&part, h, stepdown);
    assert!(!regions.is_empty());
    let maximum = regions
        .iter()
        .map(|r| r.max_thickness_mm)
        .fold(0.0, f64::max);
    let bound = stepdown + 0.5 * h * 3.0_f64.sqrt();
    assert!(
        maximum <= bound,
        "maximum thickness {maximum:.3} exceeds {bound:.3}: {regions:?}"
    );
    let faces: Vec<_> = regions
        .iter()
        .flat_map(|r| r.faces.iter().map(|id| id.0))
        .collect();
    // The tapered pocket walls, bowl wall, and bullnose boss transitions
    // are curved or sloped regions separated from the horizontal floors.
    for face in [1, 4, 13, 15, 17, 26, 27] {
        assert!(
            faces.contains(&face),
            "sloped face {face} has no attributed staircase"
        );
    }
    assert!(regions.iter().map(|r| r.volume_mm3).sum::<f64>() > 1000.0);
}
