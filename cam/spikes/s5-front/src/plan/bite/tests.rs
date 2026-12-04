use crate::{
    clearance::{ClearedColumns, PostedModel},
    eval::TravelDomain,
    section::{Level, MoveKind, Orientation, PathPoint, Point, Section, bounds},
};

use super::*;
use crate::plan::material::Material;

fn rect(lo: Point, hi: Point) -> Vec<Point> {
    vec![lo, [hi[0], lo[1]], hi, [lo[0], hi[1]], lo]
}

fn stock_and_cells(level: &Level, history: &[PathPoint]) -> (ClearedColumns, Material) {
    let (lo, hi) = bounds(&level.section.stock_polylines).unwrap();
    let radius = level.tool_radius;
    let model = PostedModel {
        cut_feed_mm_min: 1000.0,
        entry_feed_mm_min: 500.0,
        flute_length_mm: 8.0 * radius + level.stepdown(),
        blank_min: [lo[0], lo[1], level.depth - radius],
        blank_max: [hi[0], hi[1], level.top],
    };
    let mut volume = ClearedColumns::new(level, model).unwrap();
    let mut cells = Material::new(level, false).unwrap();
    for edge in history.windows(2) {
        let [a, b] = [edge[0], edge[1]];
        if b.kind.is_cut_pass() || b.kind.is_entry() {
            volume.stamp(a, b);
            if a.z_chart_depth <= level.depth + super::super::EPS
                && b.z_chart_depth <= level.depth + super::super::EPS
            {
                let count = (distance(a.xy(), b.xy()) / cells.pitch).ceil().max(1.0) as usize;
                for i in 0..=count {
                    cells.stamp(crate::plan::geometry::lerp(
                        a.xy(),
                        b.xy(),
                        i as f64 / count as f64,
                    ));
                }
            } else if b.z_chart_depth <= level.depth + super::super::EPS {
                cells.stamp(b.xy());
            }
        }
    }
    (volume, cells)
}

fn assert_certified_result(result: &Result<BitePlan, BiteGap>, level: &Level) {
    match result {
        Ok(plan) => {
            assert!(!plan.strokes.is_empty());
            assert!(plan.probes <= HEADING_PROBES_PER_COMMIT);
            let domain = TravelDomain::new(&level.section, level.tool_radius);
            for stroke in &plan.strokes {
                assert!(stroke.cut_mm.len() >= 3);
                assert!(stroke.removed_mm2 > 0.0);
                assert!(stroke.peak_deg <= 1.10 * level.max_engagement_rad.to_degrees());
                assert!(stroke.cut_mm.windows(2).all(|w| domain.legal(w[0], w[1])));
                assert!(stroke.cut_mm.windows(3).all(|w| {
                    let direction = unit(sub(w[1], w[0]));
                    let delta = sub(w[2], w[0]);
                    let extent = dot(delta, direction);
                    extent <= distance(w[0], w[1])
                        || distance(delta, scale(direction, extent)) > POST_CUT_COLLINEAR_MM
                }));
            }
        }
        Err(gap) => {
            assert!(gap.residue_mm2 > 0.0, "{gap:?}");
            assert_ne!(gap.cause, GapCause::Other(OtherCause::InvalidStockOrFrame));
        }
    }
}

fn synthetic_pinch() -> (Level, Vec<PathPoint>) {
    let shell = rect([0.0, 0.0], [8.0, 5.0]);
    let legal = vec![
        [1.0, 1.0],
        [7.0, 1.0],
        [7.0, 3.65],
        [5.0, 3.65],
        [3.0, 2.05],
        [1.0, 2.05],
        [1.0, 1.0],
    ];
    let depth = -1.0;
    let border = [[6.0, 1.65], [4.0, 1.6], [2.1, 1.6]];
    let mut history: Vec<_> = border
        .iter()
        .enumerate()
        .map(|(i, &[x, y])| PathPoint {
            x,
            y,
            z_chart_depth: depth,
            kind: if i == 0 {
                MoveKind::Rapid
            } else {
                MoveKind::Cut
            },
        })
        .collect();
    history.extend([
        crate::plan::motion::at(border[2], 1.0, MoveKind::Retract),
        crate::plan::motion::at([6.5, 3.3], 1.0, MoveKind::Rapid),
    ]);
    let level = Level {
        level: 0,
        top: 0.0,
        depth,
        tool_radius: 1.0,
        stepover: 0.5,
        max_engagement_rad: 45.0_f64.to_radians(),
        before_path: history.clone(),
        section: Section {
            orientation: Orientation::CcwOuterCwHoles,
            stock_polylines: vec![shell.clone()],
            removable_polylines: vec![shell],
            centre_domain_polylines: vec![legal],
            wall_offset_polylines: Vec::new(),
            protected_polylines: Vec::new(),
            protected_geometry: None,
            wall_geometry: None,
            domain_geometry: None,
            local_refinement: false,
            approach_stock_polylines: None,
            edges: Vec::new(),
        },
    };
    (level, history)
}

#[test]
fn tracker_api_reaches_only_earlier_pinch_start_across_a_lift() {
    let (level, history) = synthetic_pinch();
    let cursor = *history.last().unwrap();
    let (volume, cells) = stock_and_cells(&level, &history);
    let live: Vec<_> = cells.residue_points().collect();
    let target: Vec<_> = live
        .iter()
        .copied()
        .filter(|p| (1.8..=4.0).contains(&p[0]) && (2.6..=3.0).contains(&p[1]))
        .collect();
    let component = LeftoverComponent {
        cell_centres_mm: &target,
        pitch_mm: cells.pitch,
    };
    let starts: Vec<_> = bordering_swept_starts(&level, component, &history)
        .into_iter()
        .filter(|start| start.source_vertex == 1)
        .collect();
    assert_eq!(starts.len(), 1);
    let domain = TravelDomain::new(&level.section, level.tool_radius);
    let count = volume.sweep_count();
    let plan = || {
        plan_bites(
            BiteStock {
                level: &level,
                scheduled: &volume,
                committed_path: &history,
                live_cells_mm: &live,
            },
            &domain,
            component,
            cursor,
            &starts,
        )
    };
    let first = plan();
    assert_certified_result(&first, &level);
    let result = first.as_ref().unwrap();
    assert_eq!(result.approach.kind, ReachKind::Lift);
    assert_eq!(result.start_mm, history[1].xy());
    let landing = result.approach.path.last().unwrap();
    assert_eq!(landing.xy(), result.start_mm);
    assert_eq!(landing.z_chart_depth, level.depth);
    assert!(volume.clear_posted_axial(landing.xy(), level.depth));
    assert!(bite_reach::same_position(
        *result.return_to_cursor.path.last().unwrap(),
        cursor
    ));
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&plan()).unwrap(),
    );
    assert_eq!(volume.sweep_count(), count);
    eprintln!(
        "synthetic earlier start: {} strokes, {:.6} mm² removed, {:.6}s reach",
        result.strokes.len(),
        result.strokes.iter().map(|r| r.removed_mm2).sum::<f64>(),
        result.approach.seconds
    );
}

#[test]
fn tracker_api_records_gap_without_a_bordering_sweep() {
    let (level, history) = synthetic_pinch();
    let (volume, cells) = stock_and_cells(&level, &history);
    let live: Vec<_> = cells.residue_points().collect();
    let target: Vec<_> = live
        .iter()
        .copied()
        .filter(|p| p[0] > 6.2 && p[1] > 3.3)
        .collect();
    assert!(!target.is_empty());
    let component = LeftoverComponent {
        cell_centres_mm: &target,
        pitch_mm: cells.pitch,
    };
    let starts = bordering_swept_starts(&level, component, &history);
    assert!(starts.is_empty());
    let result = plan_bites(
        BiteStock {
            level: &level,
            scheduled: &volume,
            committed_path: &history,
            live_cells_mm: &live,
        },
        &TravelDomain::new(&level.section, level.tool_radius),
        component,
        *history.last().unwrap(),
        &starts,
    );
    let gap = result.unwrap_err();
    assert_eq!(gap.cause, GapCause::NoBorderingSweep);
    assert_eq!(gap.residue_mm2, target.len() as f64 * cells.pitch.powi(2));
}

/// The scratch bundle records the component masks and the complete motion
/// history through the exact cursor measured by the external replay.
#[test]
#[ignore = "requires a frozen probe bundle; set S5_BITE_PROBE"]
fn tracker_api_on_frozen_pinched_level() {
    #[derive(serde::Deserialize)]
    struct Component {
        id: usize,
        cells_mm: Vec<Point>,
    }
    #[derive(serde::Deserialize)]
    struct Probe {
        level: Level,
        model: PostedModel,
        history: Vec<PathPoint>,
        #[serde(default)]
        prior_paths: Vec<Vec<PathPoint>>,
        components: Vec<Component>,
        live_cells_mm: Vec<Point>,
    }
    let path = std::env::var_os("S5_BITE_PROBE").expect("S5_BITE_PROBE");
    let cases: Vec<Probe> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    for case in cases {
        let level = &case.level;
        let cursor = *case.history.last().unwrap();
        let mut scheduled = ClearedColumns::new(level, case.model).unwrap();
        for path in case
            .prior_paths
            .iter()
            .chain(std::iter::once(&case.history))
        {
            for w in path.windows(2) {
                if w[1].kind.is_cut_pass() || w[1].kind.is_entry() {
                    scheduled.stamp(w[0], w[1]);
                }
            }
        }
        let domain = TravelDomain::new(&level.section, level.tool_radius);
        for target in &case.components {
            let component = LeftoverComponent {
                cell_centres_mm: &target.cells_mm,
                pitch_mm: level.tool_radius / 64.0,
            };
            let starts = bordering_swept_starts(level, component, &case.history);
            let before = scheduled.sweep_count();
            let result = plan_bites(
                BiteStock {
                    level,
                    scheduled: &scheduled,
                    committed_path: &case.history,
                    live_cells_mm: &case.live_cells_mm,
                },
                &domain,
                component,
                cursor,
                &starts,
            );
            assert_certified_result(&result, level);
            assert_eq!(before, scheduled.sweep_count());
            eprintln!(
                "bite probe {}",
                serde_json::json!({
                    "level": level.level, "component": target.id,
                    "candidates": starts.len(), "area_mm2": component.cell_centres_mm.len() as f64 * component.pitch_mm.powi(2),
                    "result": result,
                })
            );
        }
    }
}
