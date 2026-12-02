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

#[test]
fn copies_enclosed_entry_with_the_original_incoming_kinds() {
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
    let planned = plan(&level).unwrap();
    assert_eq!(planned.reused_entry_chords, 1);
    assert!(
        planned.after_path.iter().any(|p| {
            p.kind == MoveKind::Plunge && p.xy() == [0.0; 2] && p.z_chart_depth == -1.0
        })
    );
}
