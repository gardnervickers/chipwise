use chipwise_cam::engine::AdaptiveGapReason;

use super::{Planned, link::at};
use crate::{ClearedColumns, Level, MoveKind, PassFamily, PassTag, PostedModel, Section};

fn rectangle(x: [f64; 2], y: [f64; 2]) -> Vec<[f64; 2]> {
    vec![[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]]
}

fn level(top: f64, depth: f64, centre_domain_polylines: Vec<Vec<[f64; 2]>>) -> Level {
    let blank = rectangle([-20.0, 20.0], [-20.0, 20.0]);
    Level {
        level: 0,
        top,
        depth,
        tool_radius: 1.0,
        stepover: 0.15,
        max_engagement_rad: 0.7,
        section: Section {
            stock_polylines: vec![blank.clone()],
            removable_polylines: vec![blank],
            centre_domain_polylines,
            wall_offset_polylines: vec![],
            protected_polylines: vec![],
        },
    }
}

fn stock(level: &Level) -> ClearedColumns {
    ClearedColumns::new(
        level,
        PostedModel {
            cut_feed_mm_min: 1200.0,
            entry_feed_mm_min: 300.0,
            flute_length_mm: 12.0,
            blank_min: [-20.0, -20.0, -8.0],
            blank_max: [20.0, 20.0, 0.0],
        },
    )
    .unwrap()
}

fn single_chord(index: usize) -> PassTag {
    PassTag {
        first_chord: index,
        last_chord: index,
        family: PassFamily::OffsetRing,
    }
}

#[test]
fn missing_arrival_preserves_gap_and_continues_at_independent_pass() {
    let level = level(
        -3.0,
        -4.0,
        vec![
            rectangle([-6.0, 6.0], [-6.0, 6.0]),
            rectangle([22.0, 29.0], [-3.0, 3.0]),
        ],
    );
    let plan = Planned::from_path(
        vec![
            at([0.0, 0.0], 1.0, MoveKind::Rapid),
            at([0.0, 0.0], level.depth, MoveKind::Link),
            at([2.0, 0.0], level.depth, MoveKind::Cut),
            at([23.0, 0.0], level.depth, MoveKind::Link),
            at([25.0, 0.0], level.depth, MoveKind::Cut),
        ],
        vec![single_chord(2), single_chord(4)],
        vec![],
    );

    let certified = plan.certify(&level, &mut stock(&level), 2.0).unwrap();
    assert_eq!(certified.pass_ends.len(), 1);
    assert_eq!(certified.path.last().unwrap().xy(), [25.0, 0.0]);
    assert_eq!(certified.skipped.len(), 1);
    let gap = &certified.skipped[0];
    assert_eq!(gap.reason, AdaptiveGapReason::NoCertifiedArrival);
    assert_eq!(gap.depth, level.depth);
    assert!(gap.area_mm2 > 6.0);
}

#[test]
fn shallow_ramp_reaches_a_blocked_station_from_a_checked_column() {
    let level = level(0.0, -0.1, vec![rectangle([-6.0, 6.0], [-6.0, 6.0])]);
    let plan = Planned::from_path(
        vec![
            at([0.0, 0.0], 1.0, MoveKind::Rapid),
            at([0.0, 0.0], level.depth, MoveKind::Link),
            at([2.0, 0.0], level.depth, MoveKind::Cut),
        ],
        vec![single_chord(2)],
        vec![],
    );

    let certified = plan.certify(&level, &mut stock(&level), 2.0).unwrap();
    assert_eq!(certified.pass_ends.len(), 1);
    assert!(certified.skipped.is_empty());
    let [from, end, cut] = certified.path.last_chunk::<3>().unwrap();
    assert_eq!(end.kind, MoveKind::Ramp);
    assert_eq!(end.z_chart_depth, level.depth);
    assert!(from.z_chart_depth > 0.0 && from.xy() != end.xy());
    assert_eq!(cut.kind, MoveKind::Cut);
}

#[test]
fn cutting_chord_that_grazes_an_island_is_skipped_before_entry() {
    let mut level = level(0., -0.5, vec![rectangle([-6., 6.], [-6., 6.])]);
    level.section.protected_polylines = vec![rectangle([-4., 0.], [-4., 0.])];
    // The midpoint clears the corner by 0.9816 mm with a 1 mm cutter radius.
    // Both end poses of this proposed cutting move clear the same island.
    let a = [-0.143, 1.0027];
    let b = [0.35383, 0.94911];
    let geometry = crate::certification::TravelDomain::new(&level.section, level.tool_radius);
    assert!(geometry.legal(a, a) && geometry.legal(b, b));
    assert!(!geometry.protected_clear(a, b));
    let proposed = Planned::from_path(
        vec![
            at(a, 1.0, MoveKind::Rapid),
            at(a, level.depth, MoveKind::Link),
            at(b, level.depth, MoveKind::Cut),
        ],
        vec![single_chord(2)],
        vec![],
    );
    let certified = proposed.certify(&level, &mut stock(&level), 2.).unwrap();
    assert!(certified.path.is_empty());
    assert!(certified.pass_ends.is_empty());
}
