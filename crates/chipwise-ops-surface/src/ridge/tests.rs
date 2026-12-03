use chipwise_geom::{Curve3, FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
use chipwise_toolpath::{Feed, Move, MoveTag, OpId, ToolId};

use super::*;

const RADIUS: f64 = 3.0;

/// A plane rising at `slope` along X, tessellated into 1 mm cells.
fn plane(slope: f64) -> TriMesh {
    let n = 40;
    let mut vertices = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            let x = f64::from(i);
            vertices.push(Point3::new(x, f64::from(j), slope * x));
        }
    }
    let mut triangles = Vec::new();
    let at = |i: u32, j: u32| j * (n + 1) + i;
    for j in 0..n {
        for i in 0..n {
            triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    let faces = vec![FaceId(1); triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        faces,
        vec![FaceInfo {
            id: FaceId(1),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .unwrap()
}

/// Ball passes along Y with contact lines `spacing` apart on the surface.
fn raster(slope: f64, spacing: f64, allowance: f64) -> Toolpath {
    let normal = Vec3::new(-slope, 0.0, 1.0).normalize();
    let run = (1.0 + slope * slope).sqrt();
    let mut moves = Vec::new();
    let mut u = 8.0;
    let mut pass = 0;
    while u <= 32.0 * run {
        let x = u / run;
        let contact = |y| Point3::new(x, y, slope * x);
        let tip = |y| contact(y) + (RADIUS + allowance) * normal - RADIUS * Vec3::Z;
        if let Some(last) = moves.last() {
            let Move { curve, .. } = last;
            moves.push(Move {
                curve: Curve3::Line {
                    from: curve.end(),
                    to: tip(8.0),
                },
                kind: MoveKind::Link,
                feed: Feed::PerMinute(1000.0),
                tag: MoveTag::default(),
            });
        }
        moves.push(Move {
            curve: Curve3::Line {
                from: tip(8.0),
                to: tip(32.0),
            },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(1000.0),
            tag: MoveTag {
                pass: Some(pass),
                ..MoveTag::default()
            },
        });
        pass += 1;
        u += spacing;
    }
    Toolpath {
        op: OpId("ridge".into()),
        tool: ToolId("ball".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        }],
        tolerance: Default::default(),
    }
}

fn cusp(spacing: f64) -> f64 {
    RADIUS - (RADIUS * RADIUS - 0.25 * spacing * spacing).sqrt()
}

fn measure(mesh: &TriMesh, path: &Toolpath, allowance: f64, limit: f64) -> RidgeReport {
    let surface = Bvh::new(mesh);
    RidgeProbe::new(&surface, path, RidgeOptions::new(RADIUS, allowance, limit))
        .unwrap()
        .measure()
        .unwrap()
}

#[test]
fn flat_raster_crest_matches_the_closed_form() {
    let mesh = plane(0.0);
    for spacing in [0.3, 0.6, 1.2] {
        let expected = cusp(spacing);
        let report = measure(&mesh, &raster(0.0, spacing, 0.0), 0.0, expected);
        assert!(report.crests > 500, "{report:?}");
        for value in [report.worst_mm, report.max_mm, report.mean_mm] {
            assert!(
                (value - expected).abs() <= 0.02 * expected + 2e-5,
                "spacing {spacing}: {report:?} vs {expected}"
            );
        }
    }
}

#[test]
fn sloped_raster_measures_along_the_surface() {
    // The contact lines are spaced along the 35° surface, so the crest is
    // the planar one. Facet normals and the transect walk must both hold.
    let mesh = plane(0.7);
    let spacing = 0.8;
    let expected = cusp(spacing);
    let report = measure(&mesh, &raster(0.7, spacing, 0.0), 0.0, expected);
    assert!(report.crests > 500, "{report:?}");
    assert!(
        (report.worst_mm - expected).abs() <= 0.02 * expected + 2e-5,
        "{report:?} vs {expected}"
    );
}

#[test]
fn allowance_is_removed_from_the_crest() {
    let mesh = plane(0.0);
    let expected = cusp(0.6);
    let report = measure(&mesh, &raster(0.0, 0.6, 0.05), 0.05, expected);
    assert!(
        (report.worst_mm - expected).abs() <= 0.02 * expected + 2e-5,
        "{report:?} vs {expected}"
    );
}

#[test]
fn single_pass_has_no_bracketed_crest() {
    let mesh = plane(0.0);
    let path = raster(0.0, 100.0, 0.0);
    let surface = Bvh::new(&mesh);
    let probe = RidgeProbe::new(&surface, &path, RidgeOptions::new(RADIUS, 0.0, 0.01)).unwrap();
    assert_eq!(probe.measure(), None);
}

#[test]
fn tune_widens_a_conservative_stepover_into_the_band() {
    let mesh = plane(0.3);
    let limit = 0.012;
    let mut spacings = Vec::new();
    let tuned = tune(limit, 0.4, 2.0, 3, |spacing| {
        spacings.push(spacing);
        let path = raster(0.3, spacing, 0.0);
        let report = measure(&mesh, &path, 0.0, limit);
        Ok::<_, ()>((path, Some(report)))
    })
    .unwrap();
    assert_eq!(tuned.outcome, TuneOutcome::InBand, "{:?}", tuned.attempts);
    let worst = tuned.attempts[tuned.chosen]
        .ridge
        .as_ref()
        .unwrap()
        .worst_mm;
    assert!((0.9 * limit..=limit).contains(&worst), "{worst}");
    assert!(spacings.len() <= 3);
    // The planar limit spacing is 0.537 mm.
    assert!(tuned.attempts[tuned.chosen].parameter > 0.5);
}

#[test]
fn tune_does_not_replan_when_at_or_over_the_band() {
    let mesh = plane(0.0);
    let limit = 0.01;
    // A 1 mm stepover leaves a 0.042 mm crest, well over the limit, and
    // 0.48 mm leaves 0.0096 mm, inside the band. Neither is replanned.
    for (spacing, outcome) in [(1.0, TuneOutcome::Over), (0.48, TuneOutcome::InBand)] {
        let mut plans = 0;
        let tuned = tune(limit, spacing, 2.0, 3, |spacing| {
            plans += 1;
            let path = raster(0.0, spacing, 0.0);
            let report = measure(&mesh, &path, 0.0, limit);
            Ok::<_, ()>((path, Some(report)))
        })
        .unwrap();
        assert_eq!(plans, 1, "{:?}", tuned.attempts);
        assert_eq!(tuned.chosen, 0);
        assert_eq!(tuned.outcome, outcome, "{:?}", tuned.attempts);
    }
}

#[test]
fn tune_keeps_the_first_plan_when_unmeasured() {
    let tuned = tune(0.01, 1.0, 1.0, 3, |x| Ok::<_, ()>((x, None))).unwrap();
    assert_eq!(tuned.outcome, TuneOutcome::Unmeasured);
    assert_eq!(tuned.plan, 1.0);
    assert_eq!(tuned.attempts.len(), 1);
}
