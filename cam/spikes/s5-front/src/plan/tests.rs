use super::{geometry::scale, *};
use crate::{
    eval,
    section::{Edge, EdgeKind, Orientation, Section},
};

fn circle(radius: f64) -> Vec<Point> {
    (0..180)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 180.0;
            scale([a.cos(), a.sin()], radius)
        })
        .collect()
}

fn open_island() -> Level {
    let stock = circle(17.0);
    let edge = stock.iter().copied().chain([stock[0]]).collect();
    Level {
        level: 0,
        top: 0.0,
        depth: -1.0,
        tool_radius: 3.0,
        stepover: 0.9,
        max_engagement_rad: (1.0_f64 - 0.9 / 3.0).acos(),
        before_path: Vec::new(),
        section: Section {
            orientation: Orientation::CcwOuterCwHoles,
            stock_polylines: vec![stock.clone()],
            approach_stock_polylines: None,
            local_refinement: false,
            removable_polylines: vec![stock],
            centre_domain_polylines: vec![circle(25.0)],
            wall_offset_polylines: Vec::new(),
            protected_polylines: Vec::new(),
            edges: vec![Edge {
                kind: EdgeKind::Open,
                points: edge,
            }],
        },
    }
}

#[test]
fn open_island_blends_complete_revolutions_and_independent_replay_checks_load() {
    let level = open_island();
    let planned = plan(&level).unwrap();
    assert!(planned.spiral_revolutions > 0);
    let metrics = eval::evaluate(&level, &planned.after_path).unwrap().metrics;
    assert_eq!(metrics.counter_flow_fraction, 0.0);
    assert_eq!(metrics.over_110_aim_fraction, 0.0);
    assert_eq!(metrics.gouge_samples, 0);
    assert!(metrics.reachable_residue_mm2 < 0.15 * std::f64::consts::PI * 17.0_f64.powi(2));
    let first = planned.after_path[0].xy();
    assert!(first[0].hypot(first[1]) > 17.0 + level.tool_radius);
}

fn enclosed_entry() -> Level {
    let mut level = open_island();
    let mut hole = circle(9.0);
    hole.reverse();
    level.section.protected_polylines = vec![circle(17.0), hole];
    level.section.removable_polylines = vec![circle(9.0)];
    level.section.centre_domain_polylines = vec![circle(5.98)];
    level.before_path = vec![
        PathPoint {
            x: 0.0,
            y: 0.0,
            z_chart_depth: 0.0,
            kind: MoveKind::Rapid,
        },
        PathPoint {
            x: 0.0,
            y: 0.0,
            z_chart_depth: -1.0,
            kind: MoveKind::Plunge,
        },
    ];
    level
}

#[test]
fn copies_enclosed_entry_with_the_original_incoming_kinds() {
    let level = enclosed_entry();
    let planned = plan(&level).unwrap();
    assert_eq!(planned.reused_entry_chords, 1);
    assert!(
        planned.after_path.iter().any(|p| {
            p.kind == MoveKind::Plunge && p.xy() == [0.0; 2] && p.z_chart_depth == -1.0
        })
    );
}

#[test]
fn rejects_a_planar_slot_mislabeled_as_ramp_after_a_plunge() {
    let mut level = enclosed_entry();
    level.before_path.push(PathPoint {
        x: 1.0,
        y: 0.0,
        z_chart_depth: level.depth,
        kind: MoveKind::Ramp,
    });
    let planned = plan(&level).unwrap();
    assert_eq!(planned.reused_entry_chords, 0);
    assert!(planned.after_path.is_empty());
    assert!(planned.fallbacks.iter().any(|notice| {
        notice.kind == "enclosed_entry_blocked"
            && notice.reason == "planar entry motion has no source ramp descent"
    }));
}

#[test]
fn reuses_floor_orbit_and_grows_ccw_without_adding_entry_to_lateral_load() {
    let mut level = enclosed_entry();
    level.before_path = (0..=90)
        .map(|i| {
            let angle = std::f64::consts::TAU * i as f64 / 45.0;
            PathPoint {
                x: 1.5 * angle.cos(),
                y: 1.5 * angle.sin(),
                z_chart_depth: -(i as f64 / 45.0).min(1.0),
                kind: if i == 0 {
                    MoveKind::Rapid
                } else {
                    MoveKind::Ramp
                },
            }
        })
        .collect();
    let planned = plan(&level).unwrap();
    assert_eq!(planned.reused_entry_chords, 90);
    assert!(planned.spiral_revolutions > 0);
    let first_cut = planned
        .after_path
        .windows(2)
        .find(|w| w[1].kind == MoveKind::Cut)
        .unwrap();
    assert!(first_cut[1].y > first_cut[0].y);
    let replay = eval::evaluate(&level, &planned.after_path).unwrap().metrics;
    assert!(replay.entry_max_deg > 1.10 * replay.aim_deg);
    assert!(replay.engagement_max_deg <= 1.10 * replay.aim_deg);
    assert_eq!(replay.gouge_samples, 0);
}

#[test]
fn partial_wall_offsets_use_checked_returns_and_finish_at_the_wall() {
    let mut level = open_island();
    let rectangle = |lo: Point, hi: Point| vec![lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]];
    let blank = rectangle([0.0, 0.0], [70.0, 45.0]);
    let part = rectangle([0.8, 0.8], [54.0, 44.2]);
    let wall_radius = 3.4;
    let mut wall = Vec::new();
    for (&corner, quarter) in part.iter().zip(2..6) {
        for i in 0..=24 {
            let angle = std::f64::consts::FRAC_PI_2 * (quarter as f64 + i as f64 / 24.0);
            wall.push([
                corner[0] + wall_radius * angle.cos(),
                corner[1] + wall_radius * angle.sin(),
            ]);
        }
    }
    wall.reverse();
    level.section = Section {
        orientation: Orientation::CcwOuterCwHoles,
        stock_polylines: vec![blank.clone()],
        approach_stock_polylines: None,
        local_refinement: false,
        removable_polylines: vec![rectangle([54.0, 2.0], [70.0, 43.0])],
        centre_domain_polylines: vec![rectangle([-4.5, -4.5], [74.5, 49.5]), wall.clone()],
        wall_offset_polylines: vec![wall],
        protected_polylines: vec![part],
        edges: blank
            .iter()
            .zip(blank.iter().cycle().skip(1))
            .map(|(&a, &b)| Edge {
                kind: EdgeKind::Open,
                points: vec![a, b],
            })
            .collect(),
    };

    let planned = plan(&level).unwrap();
    assert!(planned.pass_tags.len() > 1);
    assert!(
        planned
            .pass_tags
            .iter()
            .all(|pass| pass.family == PassFamily::OffsetRing)
    );
    assert!(planned.after_path.windows(2).any(|pair| {
        pair[1].kind == MoveKind::Rapid
            && pair
                .iter()
                .all(|p| (p.z_chart_depth - level.depth).abs() < EPS)
            && distance(pair[0].xy(), pair[1].xy()) > EPS
    }));
    let cuts: Vec<_> = planned
        .after_path
        .iter()
        .filter(|p| p.kind == MoveKind::WallContour)
        .collect();
    assert!(cuts.iter().any(|p| p.y < 6.0));
    assert!(cuts.iter().any(|p| p.y > 39.0));
    let (evaluation, verification) = eval::evaluate_tagged_after(
        &level,
        &planned.after_path,
        &[],
        planned.finish_stretch_mm,
        &planned.pass_tags,
        &planned.lead_tags,
        &planned.path_exceptions,
    )
    .unwrap();
    assert!(verification.passed());
    assert_eq!(evaluation.metrics.cut_crossings, 0);
}
