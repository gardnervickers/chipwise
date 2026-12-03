//! Per-entry timing and descent from decoded motion and replayed stock.

use std::collections::BTreeMap;

use chipwise_camcheck::posted::PostedReplay;
use chipwise_geom::{Curve3, Point3};
use chipwise_toolpath::{Move, MoveKind};
use serde::Serialize;

use crate::Bounds;

use super::{ChartMove, EntryOrigin};

#[derive(Default, Serialize)]
pub(super) struct EntryTrace {
    approach: Option<Approach>,
    posted_path_mm: f64,
    descending_mm: f64,
    above_blank_descent_mm: f64,
    below_blank_descent_before_first_removal_mm: f64,
    secs_before_first_removal: f64,
    secs_without_sampled_removal: f64,
    secs_with_sampled_removal: f64,
    native_helix_s: f64,
    programmed_feed_mm_min: Option<[f64; 2]>,
    native_helix_pitch_mm_per_turn: Option<[f64; 2]>,
    #[serde(skip)]
    removed_stock: bool,
}

#[derive(Serialize)]
struct Approach {
    from_chart: [f64; 3],
    to_chart: [f64; 3],
    rapid_s: f64,
    fed_link_s: f64,
    stock_checked: bool,
    stock_collisions: usize,
}

impl EntryTrace {
    pub(super) fn new(
        replay: &PostedReplay,
        levels: &BTreeMap<(usize, usize), usize>,
        collisions: &BTreeMap<usize, usize>,
        first: usize,
        level: usize,
        chart: impl Fn(Point3) -> [f64; 3],
    ) -> Self {
        let motion = &replay.sweep.motion;
        let mut approach = None::<Approach>;
        for i in (0..first).rev() {
            let origin = &motion.origins[i];
            let rapid = replay.commanded_rapid[i];
            if levels.get(&(origin.span, origin.item)) != Some(&level)
                || (!rapid && origin.kind != MoveKind::Link)
            {
                break;
            }
            let from = chart(origin.from.tip);
            let to = chart(origin.to.tip);
            if from[2] <= to[2] + 1e-7 || (from[0] - to[0]).hypot(from[1] - to[1]) > 1e-7 {
                break;
            }
            let timed = &motion.moves[i];
            let descent = approach.get_or_insert(Approach {
                from_chart: from,
                to_chart: to,
                rapid_s: 0.0,
                fed_link_s: 0.0,
                stock_checked: true,
                stock_collisions: 0,
            });
            descent.from_chart = from;
            descent.stock_checked &= timed.rapid;
            descent.stock_collisions += collisions.get(&timed.line).copied().unwrap_or(0);
            if rapid {
                descent.rapid_s += timed.t1 - timed.t0;
            } else {
                descent.fed_link_s += timed.t1 - timed.t0;
            }
        }
        Self {
            approach,
            ..Self::default()
        }
    }

    pub(super) fn observe(
        &mut self,
        from: [f64; 3],
        to: [f64; 3],
        seconds: f64,
        removed_stock: bool,
        blank_top: f64,
        source: EntryOrigin,
    ) {
        let descent = (from[2] - to[2]).max(0.0);
        let above_blank = (from[2].max(blank_top) - to[2].max(blank_top)).max(0.0);
        self.posted_path_mm += Point3::from_array(from).distance(Point3::from_array(to));
        self.descending_mm += descent;
        self.above_blank_descent_mm += above_blank;
        self.removed_stock |= removed_stock;
        // Replay removal is attributed to the whole decoded sweep chord. The
        // prefix ends at the start of the first chord with sampled removal.
        if !self.removed_stock {
            self.below_blank_descent_before_first_removal_mm += (descent - above_blank).max(0.0);
            self.secs_before_first_removal += seconds;
        }
        if removed_stock {
            self.secs_with_sampled_removal += seconds;
        } else {
            self.secs_without_sampled_removal += seconds;
        }
        if source.kind == "helix" {
            self.native_helix_s += seconds;
        }
        extend_range(
            &mut self.programmed_feed_mm_min,
            source.programmed_feed_mm_min,
        );
        extend_range(
            &mut self.native_helix_pitch_mm_per_turn,
            source.helix_pitch_mm_per_turn,
        );
    }
}

fn extend_range(range: &mut Option<[f64; 2]>, value: Option<f64>) {
    if let Some(value) = value {
        let range = range.get_or_insert([value, value]);
        range[0] = range[0].min(value);
        range[1] = range[1].max(value);
    }
}

pub(super) fn blank_top(stock: Bounds, chart: impl Fn(Point3) -> [f64; 3]) -> f64 {
    let mut top = f64::NEG_INFINITY;
    for x in [stock.min[0], stock.max[0]] {
        for y in [stock.min[1], stock.max[1]] {
            for z in [stock.min[2], stock.max[2]] {
                top = top.max(chart(Point3::new(x, y, z))[2]);
            }
        }
    }
    top
}

/// The skipped and first retained turns must be the original straight ramp
/// segments. A tessellated curved entry must never qualify as a rectangular slot.
pub(super) fn has_linear_slot(
    entries: &[(ChartMove, &Move)],
    start: Point3,
    landing: Point3,
) -> bool {
    const LEGS: usize = 4;
    const TOL: f64 = 1e-7;
    let straight_ramp = |(_, motion): &(ChartMove, &Move)| {
        motion.kind == MoveKind::Ramp && matches!(motion.curve, Curve3::Line { .. })
    };
    for (index, (source, _)) in entries.iter().enumerate() {
        if source.points[0].distance(landing) > TOL {
            continue;
        }
        let Some(retained) = entries.get(index..index + LEGS) else {
            continue;
        };
        if !retained.iter().all(straight_ramp) {
            continue;
        }
        let mut head = landing;
        let mut count = 0;
        for (prior, motion) in entries[..index].iter().rev() {
            if motion.kind != MoveKind::Ramp || prior.points.last().unwrap().distance(head) > TOL {
                break;
            }
            if !matches!(motion.curve, Curve3::Line { .. }) {
                count = 0;
                break;
            }
            head = prior.points[0];
            count += 1;
        }
        let vertices = |i: usize| retained[i].0.points[0].truncate();
        if count >= LEGS
            && count % LEGS == 0
            && head.truncate().distance(start.truncate()) <= TOL
            && head.z <= start.z + TOL
            && retained[LEGS - 1]
                .0
                .points
                .last()
                .unwrap()
                .truncate()
                .distance(landing.truncate())
                <= TOL
            && entries[index - count..index]
                .chunks_exact(LEGS)
                .all(|turn| {
                    turn.iter().enumerate().all(|(i, (source, _))| {
                        source.points[0].truncate().distance(vertices(i)) <= TOL
                    })
                })
        {
            return true;
        }
    }
    false
}
