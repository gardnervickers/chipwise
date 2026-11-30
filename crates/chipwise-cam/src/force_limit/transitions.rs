//! Assign modal F targets from local stock/force ceilings. Keep a common
//! programmed feed through contiguous contact wherever the legal intervals
//! intersect. Only proven clear distance is available for a planned transition.
//! LinuxCNC controls the actual velocity along the exact path.
use super::feed_ticks;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub id: u64,
    pub length_mm: f64,
    pub ceiling: f64,
    pub floor: f64,
    pub clear: bool,
    pub break_before: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionReport {
    pub policy: &'static str,
    pub acceleration_mm_s2: f64,
    pub acceleration_source: String,
    pub steady_cut_runs: usize,
    pub clear_feed_changes: usize,
    pub loaded_feed_changes: usize,
    /// Adjacent constraints that cannot be bridged in proven clear travel.
    pub controller_limited_transitions: usize,
}

struct Span {
    blocks: Range<usize>,
    floor: u64,
    ceiling: u64,
    clear: bool,
    length: f64,
}

#[derive(Clone, Copy)]
struct Node {
    ticks: u64,
    floor: u64,
    /// Millimetres of available clear travel from the preceding node.
    distance: f64,
}

fn floor_ticks(floor: f64, scale: f64) -> u64 {
    // Installed feeds use integer controller units. Correct either direction
    // of floating error on an exact decimal floor.
    let n = (floor * scale).floor() as u64;
    if n as f64 / scale < floor {
        n + 1
    } else {
        n.max(1)
    }
}

fn reachable(from: u64, distance: f64, accel: f64, scale: f64) -> u64 {
    if distance == 0. {
        return from;
    }
    let speed = from as f64 / (60. * scale);
    let rate = speed.mul_add(speed, 2. * accel * distance).sqrt() * 60.;
    let ticks = (rate * scale).floor() as u64;
    // Round down for a ceiling; increasing travel can always preserve 'from'.
    let ticks = if ticks as f64 / scale > rate {
        ticks.saturating_sub(1)
    } else {
        ticks
    };
    ticks.max(from)
}

pub(crate) fn solve(
    blocks: &[Block],
    acceleration_mm_s2: f64,
    decimals: usize,
) -> Result<(BTreeMap<u64, f64>, TransitionReport), String> {
    if !acceleration_mm_s2.is_finite() || acceleration_mm_s2 <= 0. || !(2..=9).contains(&decimals) {
        return Err("Invalid feed-transition acceleration or controller precision".into());
    }
    let scale = 10_f64.powi(decimals as i32);
    let mut feeds = BTreeMap::new();
    let mut report = TransitionReport {
        policy: "steady-in-cut",
        acceleration_mm_s2,
        acceleration_source: String::new(),
        steady_cut_runs: 0,
        clear_feed_changes: 0,
        loaded_feed_changes: 0,
        controller_limited_transitions: 0,
    };
    for chain in blocks.chunk_by(|_, next| !next.break_before) {
        schedule_chain(chain, acceleration_mm_s2, scale, &mut feeds, &mut report)?;
    }
    Ok((feeds, report))
}

fn schedule_chain(
    blocks: &[Block],
    accel: f64,
    scale: f64,
    feeds: &mut BTreeMap<u64, f64>,
    report: &mut TransitionReport,
) -> Result<(), String> {
    let mut spans: Vec<Span> = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        if !block.floor.is_finite()
            || block.floor < 0.
            || block.floor > block.ceiling
            || !block.length_mm.is_finite()
            || block.length_mm < 0.
        {
            return Err(format!(
                "Invalid feed-transition bounds on motion {}",
                block.id
            ));
        }
        let hi = feed_ticks(block.ceiling, scale)?;
        let lo = floor_ticks(block.floor, scale);
        if lo > hi {
            return Err(format!(
                "No programmable feed in the interval on motion {}",
                block.id
            ));
        }
        if let Some(last) = spans.last_mut()
            && !block.clear
            && !last.clear
            && last.floor.max(lo) <= last.ceiling.min(hi)
        {
            last.floor = last.floor.max(lo);
            last.ceiling = last.ceiling.min(hi);
            last.blocks.end = i + 1;
            continue;
        }
        if !block.clear {
            report.steady_cut_runs += 1;
        }
        spans.push(Span {
            blocks: i..i + 1,
            floor: lo,
            ceiling: hi,
            clear: block.clear,
            length: block.length_mm,
        });
    }

    // A cutting plateau is a single speed node: it donates zero distance.
    // Each clear block has two endpoints, so its full length is spent exactly
    // once, even when acceleration and braking both cross a multi-block gap.
    let mut nodes = Vec::with_capacity(spans.len() * 2);
    let mut indices = Vec::with_capacity(spans.len());
    for s in &spans {
        let first = nodes.len();
        let node = Node {
            ticks: s.ceiling,
            floor: s.floor,
            distance: 0.,
        };
        nodes.push(node);
        if s.clear {
            nodes.push(Node {
                distance: s.length,
                ..node
            });
        }
        indices.push((first, nodes.len() - 1));
    }
    // A reversal, rapid or state boundary can require a complete stop. Air
    // before and after it is two separate acceleration/braking budgets. If a
    // stop touches material directly, the controller ramps within that cut.
    let has_cut = spans.iter().any(|s| !s.clear);
    let start_in_air = has_cut && blocks[0].break_before && spans[0].clear;
    let end_in_air = has_cut && spans.last().unwrap().clear;
    if start_in_air {
        nodes[0].ticks = 0;
        nodes[0].floor = 0;
    }
    if end_in_air {
        let last = nodes.last_mut().unwrap();
        last.ticks = 0;
        last.floor = 0;
    }
    for i in 1..nodes.len() {
        let bound = reachable(nodes[i - 1].ticks, nodes[i].distance, accel, scale);
        nodes[i].ticks = nodes[i].ticks.min(bound).max(nodes[i].floor);
    }
    for i in (1..nodes.len()).rev() {
        let bound = reachable(nodes[i].ticks, nodes[i].distance, accel, scale);
        nodes[i - 1].ticks = nodes[i - 1].ticks.min(bound).max(nodes[i - 1].floor);
    }

    // Preselect the upcoming cut feed in clear blocks when their own caps and
    // travel permit. Avoid a brief high-F excursion between identical cuts.
    let mut next_cut = vec![None; spans.len()];
    let mut next = None;
    for (i, s) in spans.iter().enumerate().rev() {
        if !s.clear {
            next = Some(nodes[indices[i].0].ticks);
        }
        next_cut[i] = next;
    }
    let mut prior: Option<(u64, bool)> = None;
    for (i, s) in spans.iter().enumerate() {
        let (first, last) = indices[i];
        let bound = nodes[last].ticks;
        let target = if end_in_air && i + 1 == spans.len() {
            // LinuxCNC brakes to rest at the boundary. Command a positive
            // travel feed, even when the desired terminal velocity is zero.
            prior.map_or(s.ceiling, |(speed, _)| speed).clamp(s.floor, s.ceiling)
        } else if s.clear {
            let want = next_cut[i].or_else(|| prior.map(|p| p.0)).unwrap_or(bound);
            let start = prior.map_or(nodes[first].ticks, |p| p.0.min(nodes[first].ticks));
            // If immediate braking to 'want' needs more room, approach it over
            // successive clear blocks. The two-sided envelope anticipates any
            // tighter ceiling beyond this block, including the first loaded one.
            let v = start as f64 / (scale * 60.);
            let min_end = v.mul_add(v, -2. * accel * s.length).max(0.).sqrt() * 60.;
            let max_end = reachable(start, s.length, accel, scale);
            want.max(floor_ticks(min_end, scale).min(start))
                .min(max_end)
                .min(bound)
                .max(s.floor)
        } else {
            bound
        };
        if let Some((previous, was_clear)) = prior
            && previous != target
        {
            if was_clear || s.clear {
                report.clear_feed_changes += 1;
            } else {
                report.loaded_feed_changes += 1;
            }
        }
        for b in &blocks[s.blocks.clone()] {
            if feeds.insert(b.id, target as f64 / scale).is_some() {
                return Err(format!(
                    "Duplicate source motion {} in transition schedule",
                    b.id
                ));
            }
        }
        prior = Some((target, s.clear));
    }
    report.controller_limited_transitions += nodes
        .windows(2)
        .filter(|pair| {
            let (a, b) = (pair[0].ticks, pair[1].ticks);
            a.max(b) > reachable(a.min(b), pair[1].distance, accel, scale)
        })
        .count();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(id: u64, length_mm: f64, ceiling: f64, floor: f64, clear: bool) -> Block {
        Block {
            id,
            length_mm,
            ceiling,
            floor,
            clear,
            break_before: false,
        }
    }

    #[test]
    fn short_force_spike_sets_one_rate_through_uninterrupted_contact() {
        let cuts = [
            motion(1, 20., 1800., 500., false),
            motion(2, 0.01, 780., 500., false),
            motion(3, 20., 1800., 500., false),
        ];
        let (f, report) = solve(&cuts, 100., 4).unwrap();
        assert_eq!(f.values().copied().collect::<Vec<_>>(), [780.; 3]);
        assert_eq!(
            (
                report.steady_cut_runs,
                report.loaded_feed_changes,
                report.controller_limited_transitions
            ),
            (1, 0, 0)
        );
    }

    #[test]
    fn reserves_air_distance_before_raising_feed_and_before_next_engagement() {
        // 600 -> 1800 mm/min (10 -> 30 mm/s) needs 4 mm at 100 mm/s².
        for (first, last) in [(600., 1800.), (1800., 600.)] {
            for gap in [0., 0.1, 1., 3.9, 4., 8.] {
                let cuts = [
                    motion(1, 50., first, 100., false),
                    motion(2, gap, 3000., 0., true),
                    motion(3, 50., last, 100., false),
                ];
                let (f, r) = solve(&cuts, 100., 4).unwrap();
                let possible = (100. + 2. * 100. * gap).sqrt() * 60.;
                assert!((f[&1].max(f[&3]) - possible.min(1800.)).abs() < 0.00011);
                assert_eq!(f[&2], f[&3], "prepare the next cut in the clear gap");
                assert_eq!(r.loaded_feed_changes, 0);
                assert_eq!(r.controller_limited_transitions, 0);
            }
        }
    }

    #[test]
    fn does_not_borrow_last_cuts_distance_or_rapid_distance() {
        let mut blocks = [
            motion(1, 20., 600., 500., false),
            motion(2, 50., 1000., 0., true),
            motion(3, 0.12, 4000., 0., true),
            motion(4, 999., 3000., 500., false),
        ];
        let (f, _) = solve(&blocks, 100., 4).unwrap();
        let expected = (1000_f64.powi(2) + 2. * 100. * 0.12 * 3600.).sqrt();
        assert!((f[&4] - expected).abs() < 0.00011);
        blocks[3].break_before = true;
        let (isolated, r) = solve(&blocks, 100., 4).unwrap();
        assert_eq!(isolated[&4], 3000.);
        assert_eq!(r.controller_limited_transitions, 0);
    }

    #[test]
    fn reversal_splits_air_into_separate_braking_and_from_rest_distances() {
        let mut blocks = [
            motion(1, 20., 1800., 100., false),
            motion(2, 3., 3000., 0., true),
            motion(3, 3., 3000., 0., true),
            motion(4, 20., 1800., 100., false),
        ];
        blocks[2].break_before = true;
        let (f, r) = solve(&blocks, 100., 4).unwrap();
        let from_rest = (2_f64 * 100. * 3.).sqrt() * 60.;
        for id in 1..=4 {
            assert!((f[&id] - from_rest).abs() < 0.00011);
        }
        assert_eq!(r.controller_limited_transitions, 0);
        blocks[2].length_mm = 0.1;
        let (f, _) = solve(&blocks, 100., 4).unwrap();
        assert!((f[&4] - (2_f64 * 100. * 0.1).sqrt() * 60.).abs() < 0.00011);
    }

    #[test]
    fn incompatible_entry_feed_is_reported_and_respects_both_intervals() {
        let blocks = [
            motion(1, 8., 382.3357, 192., false),
            motion(2, 18., 1800., 1284.6559, false),
            motion(3, 5., 1930., 1290., false),
        ];
        let (f, r) = solve(&blocks, 100., 4).unwrap();
        assert!(f[&1] <= 382.3357);
        assert!(f[&2] >= 1290. && f[&2] <= 1800.);
        assert_eq!(f[&2], f[&3]);
        assert_eq!(
            (r.loaded_feed_changes, r.controller_limited_transitions),
            (1, 1)
        );
    }

    #[test]
    fn air_between_equal_cuts_has_no_pointless_feed_excursion() {
        let (f, _) = solve(
            &[
                motion(1, 5., 900., 200., false),
                motion(2, 0.05, 4200., 0., true),
                motion(3, 20., 4200., 0., true),
                motion(4, 5., 900., 200., false),
            ],
            500.,
            4,
        )
        .unwrap();
        assert!(f.values().all(|v| *v == 900.));
    }

    #[test]
    fn invalid_inputs_or_unrepresentable_floor_refuse() {
        assert!(solve(&[motion(1, 1., 0.0099, 0.0099, false)], 100., 2).is_err());
        assert!(solve(&[motion(1, 1., 300., 310., false)], 100., 4).is_err());
        assert!(solve(&[motion(1, -1., 300., 0., true)], 100., 4).is_err());
        assert!(solve(&[], 0., 4).is_err());
        assert!(
            solve(
                &[
                    motion(1, 2., 300., 10., false),
                    motion(1, 3., 300., 10., false)
                ],
                100.,
                4
            )
            .is_err()
        );
    }
}
