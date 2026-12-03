//! Level coverage and arrival evidence from decoded motion and replayed stock.

use std::{collections::BTreeMap, ops::RangeInclusive};

use chipwise_camcheck::{Case, posted::PostedReplay};
use chipwise_geom::{Chart, Part, Point3, PointIn, Rigid};
use chipwise_sim::{
    stock::{
        Settings,
        planning::{self, EngagementReplay, ProfileSlab, SlabRadius},
    },
    tool::{Component, Tool},
};
use chipwise_toolpath::MoveKind;
use serde::Serialize;
use serde_json::Value;

use crate::Bounds;

use super::{DEPTH_MATCH_MM, REPLAY_SPACING};

const FLOOR_OFFSET_MM: f64 = 0.0001;
const REVERSAL_DOT: f64 = -0.848_048_096_156_426; // cos(148 degrees)

#[derive(Default)]
struct LevelAudit {
    posted_move_count: usize,
    floor_cut_mm: f64,
    floor_entry: bool,
    retract_groups: usize,
    station_returns: usize,
    stock_windows: Vec<[f64; 2]>,
    rapid_approaches: Vec<RapidApproach>,
    rapid_collisions: Vec<RapidCollision>,
}

#[derive(Serialize)]
struct RapidApproach {
    kind: &'static str,
    from_chart: [f64; 3],
    to_chart: [f64; 3],
    time_s: f64,
    first_nc_line: usize,
    last_nc_line: usize,
    stock_checked: bool,
    stock_collision_count: usize,
}

#[derive(Serialize)]
struct RapidCollision {
    nc_line: usize,
    source_span: usize,
    source_item: usize,
    component: Component,
    chart_point: [f64; 3],
    time_s: f64,
    volume_mm3: f64,
}

#[derive(Serialize)]
struct LevelEvidence {
    level: usize,
    depth: f64,
    level_present: bool,
    floor_cut: bool,
    floor_entry: bool,
    posted_move_count: usize,
    cut_length_mm: f64,
    removed_area_mm2: f64,
    removed_area_pitch_mm: f64,
    removed_area_chart_z: f64,
    retract_groups: usize,
    station_returns: usize,
    rapid_approaches: Vec<RapidApproach>,
    rapid_collisions: Vec<RapidCollision>,
}

pub(super) fn levels(
    replay: &PostedReplay,
    case: &Case,
    tool: &Tool,
    stock: Bounds,
    frame: Rigid<Chart, Part>,
    sources: &BTreeMap<(usize, usize), usize>,
    depths: &[f64],
) -> Vec<Value> {
    let motion = &replay.sweep.motion;
    let chart = |point| {
        frame
            .inverse()
            .apply_point(PointIn::new(point))
            .into_inner()
    };
    let source_levels: Vec<_> = motion
        .origins
        .iter()
        .map(|origin| sources.get(&(origin.span, origin.item)).copied())
        .collect();
    let mut audits: Vec<_> = depths.iter().map(|_| LevelAudit::default()).collect();
    let mut rapid_collisions_by_line = BTreeMap::<usize, usize>::new();
    for collision in &replay.sweep.simulation.collisions {
        let Some(index) = collision.line.checked_sub(1) else {
            continue;
        };
        if !replay.commanded_rapid[index] {
            continue;
        }
        *rapid_collisions_by_line.entry(index).or_default() += 1;
        if let Some(level) = source_levels[index] {
            let origin = &motion.origins[index];
            audits[level].rapid_collisions.push(RapidCollision {
                nc_line: replay.physical_lines[index],
                source_span: origin.span,
                source_item: origin.item,
                component: collision.component,
                chart_point: chart(Point3::from_array(collision.location)).to_array(),
                time_s: collision.t,
                volume_mm3: collision.volume_mm3,
            });
        }
    }

    for (index, origin) in motion.origins.iter().enumerate() {
        let Some(level) = source_levels[index] else {
            continue;
        };
        let audit = &mut audits[level];
        let prior = index
            .checked_sub(1)
            .filter(|&i| source_levels[i] == Some(level));
        let timed = &motion.moves[index];
        let from = chart(origin.from.tip);
        let to = chart(origin.to.tip);
        let heading = (to - from).truncate();
        let at_floor = |z: f64| (z - depths[level]).abs() <= DEPTH_MATCH_MM;
        audit.posted_move_count += 1;
        if prior.is_some() {
            audit.stock_windows.last_mut().unwrap()[1] = timed.t1;
        } else {
            audit.stock_windows.push([timed.t0, timed.t1]);
        }
        if origin.kind == MoveKind::Retract
            && prior.is_none_or(|i| motion.origins[i].kind != MoveKind::Retract)
        {
            audit.retract_groups += 1;
        }
        if !replay.commanded_rapid[index] && at_floor(to.z) {
            if origin.kind == MoveKind::Cut && at_floor(from.z) && heading.length() > 1e-7 {
                audit.floor_cut_mm += heading.length();
                if let Some(i) = prior.filter(|&i| {
                    motion.origins[i].kind == MoveKind::Link && !replay.commanded_rapid[i]
                }) {
                    let link = &motion.origins[i];
                    let link_start = chart(link.from.tip);
                    let link_end = chart(link.to.tip);
                    let incoming = (link_end - link_start).truncate();
                    if at_floor(link_start.z)
                        && at_floor(link_end.z)
                        && incoming.length() > 1e-7
                        && incoming.normalize().dot(heading.normalize()) < REVERSAL_DOT
                    {
                        audit.station_returns += 1;
                    }
                }
            }
            audit.floor_entry |= matches!(origin.kind, MoveKind::Ramp | MoveKind::Plunge);
        }
        let descending = |i: usize| {
            let origin = &motion.origins[i];
            let from = chart(origin.from.tip);
            let to = chart(origin.to.tip);
            source_levels[i] == Some(level)
                && replay.commanded_rapid[i]
                && to.z < from.z - 1e-7
                && to.truncate().distance(from.truncate()) < 1e-7
        };
        if at_floor(to.z) && !at_floor(from.z) && descending(index) {
            let first = (0..index)
                .rev()
                .take_while(|&i| descending(i))
                .last()
                .unwrap_or(index);
            let range = first..=index;
            let stock_collision_count: usize = rapid_collisions_by_line
                .range(RangeInclusive::new(first, index))
                .map(|(_, count)| count)
                .sum();
            let stock_checked = range.clone().all(|i| motion.moves[i].rapid);
            let blank_gap = (0..2)
                .map(|axis| {
                    let value = origin.to.tip[axis];
                    value - value.clamp(stock.min[axis], stock.max[axis])
                })
                .fold(0.0_f64, f64::hypot);
            let kind = if !stock_checked {
                "unchecked_rapid"
            } else if stock_collision_count != 0 {
                "blocked_rapid"
            } else if blank_gap >= tool.diameter * 0.5 - 1e-7 {
                "open_edge"
            } else {
                "inside_cleared"
            };
            audit.rapid_approaches.push(RapidApproach {
                kind,
                from_chart: chart(motion.origins[first].from.tip).to_array(),
                to_chart: to.to_array(),
                time_s: timed.t1 - motion.moves[first].t0,
                first_nc_line: replay.physical_lines[first],
                last_nc_line: replay.physical_lines[index],
                stock_checked,
                stock_collision_count,
            });
        }
    }

    let radius = tool.diameter * 0.5;
    let cutter = ProfileSlab {
        z: [0.0, tool.flute_length.min(tool.stickout)],
        radius: SlabRadius::Linear {
            low: radius,
            high: radius,
        },
        component: Component::Cutter,
    };
    let cutting_moves: Vec<_> = motion.moves.iter().copied().filter(|m| !m.rapid).collect();
    let history = planning::sweep(
        &cutting_moves,
        case.stock,
        &BTreeMap::from([(tool.number, vec![cutter])]),
        Settings {
            spacing: Some(0.5),
            finish_tolerance: case.tolerance_mm,
        },
        None,
    )
    .unwrap()
    .stock
    .engagement_replay();

    let mut minimum = [f64::INFINITY; 2];
    let mut maximum = [f64::NEG_INFINITY; 2];
    for x in [stock.min[0], stock.max[0]] {
        for y in [stock.min[1], stock.max[1]] {
            for z in [stock.min[2], stock.max[2]] {
                let point = chart(Point3::new(x, y, z));
                for axis in 0..2 {
                    minimum[axis] = minimum[axis].min(point[axis]);
                    maximum[axis] = maximum[axis].max(point[axis]);
                }
            }
        }
    }
    audits
        .into_iter()
        .zip(depths.iter().copied())
        .enumerate()
        .map(|(level, (audit, depth))| {
            let plane = depth + FLOOR_OFFSET_MM;
            let area = removed_area(
                &history,
                stock,
                frame,
                minimum,
                maximum,
                plane,
                &audit.stock_windows,
            );
            let floor_cut = audit.floor_cut_mm > 0.0;
            serde_json::to_value(LevelEvidence {
                level,
                depth,
                level_present: floor_cut || audit.floor_entry || area > 0.0,
                floor_cut,
                floor_entry: audit.floor_entry,
                posted_move_count: audit.posted_move_count,
                cut_length_mm: audit.floor_cut_mm,
                removed_area_mm2: area,
                removed_area_pitch_mm: REPLAY_SPACING,
                removed_area_chart_z: plane,
                retract_groups: audit.retract_groups,
                station_returns: audit.station_returns,
                rapid_approaches: audit.rapid_approaches,
                rapid_collisions: audit.rapid_collisions,
            })
            .unwrap()
        })
        .collect()
}

/// Newly removed area in this level's chronological windows. The stock starts
/// as the input blank, and only posted cutting poses enter the temporal sweep.
fn removed_area(
    history: &EngagementReplay,
    stock: Bounds,
    frame: Rigid<Chart, Part>,
    minimum: [f64; 2],
    maximum: [f64; 2],
    plane: f64,
    windows: &[[f64; 2]],
) -> f64 {
    if windows.is_empty() {
        return 0.0;
    }
    let cells: [usize; 2] = std::array::from_fn(|axis| {
        ((maximum[axis] - minimum[axis]) / REPLAY_SPACING).ceil() as usize
    });
    let mut removed = 0;
    let mut row = Vec::with_capacity(cells[0]);
    let mut before = vec![false; cells[0]];
    let mut after = vec![false; cells[0]];
    for y in 0..cells[1] {
        row.clear();
        for x in 0..cells[0] {
            let point = frame
                .apply_point(PointIn::new(Point3::new(
                    minimum[0] + (x as f64 + 0.5) * REPLAY_SPACING,
                    minimum[1] + (y as f64 + 0.5) * REPLAY_SPACING,
                    plane,
                )))
                .into_inner();
            if point.cmpge(Point3::from_array(stock.min)).all()
                && point.cmple(Point3::from_array(stock.max)).all()
            {
                row.push(point.to_array());
            }
        }
        for &[start, end] in windows {
            let count = row.len();
            history.removed_before_batch(&row, start, &mut before[..count]);
            history.removed_before_batch(&row, end, &mut after[..count]);
            removed += (0..count).filter(|&i| !before[i] && after[i]).count();
        }
    }
    removed as f64 * REPLAY_SPACING.powi(2)
}
