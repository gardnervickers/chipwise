//! Shorten native entries using certified descent columns.

use crate::{
    clearance::ClearedColumns,
    plan::geometry::{dot, left, sub},
    section::{MoveKind, PathPoint},
};

const MAX_ENTRY_PREFIX_CHORDS: usize = 4096;
const MAX_SLOT_LANDING_CHECKS: usize = 8;
const FLOOR_TOL: f64 = 0.001;

pub(in crate::plan) struct EntryPrefix {
    pub landing: usize,
    pub air_seconds: f64,
    pub slot_replay: bool,
}

/// Choose an air landing that preserves the source entry's swept volume.
/// A prefix can be bypassed when it is already clear or a deeper slot turn
/// resweeps it. The retained descent uses the original entry floor.
pub(in crate::plan) fn air_prefix(
    entry: &[PathPoint],
    stock: &mut ClearedColumns,
    floor_z: f64,
) -> Option<EntryPrefix> {
    let mut landing = 0;
    for [a, b] in entry
        .windows(2)
        .map(|pair| [pair[0], pair[1]])
        .take(MAX_ENTRY_PREFIX_CHORDS)
    {
        if !b.kind.is_entry()
            || b.z_chart_depth <= floor_z + FLOOR_TOL
            || !stock.clear_entry_chord(a, b)
        {
            break;
        }
        landing += 1;
    }
    let slot = slot_landing(entry, stock, floor_z).filter(|&slot| slot > landing);
    let landing = slot.unwrap_or(landing);
    (landing > 0).then(|| EntryPrefix {
        landing,
        // The chord length ignores exact-stop delays and is a lower bound
        // on the elapsed time for the source motion at its entry feed.
        air_seconds: entry[..=landing]
            .windows(2)
            .map(|p| {
                (p[1].x - p[0].x)
                    .hypot(p[1].y - p[0].y)
                    .hypot(p[1].z_chart_depth - p[0].z_chart_depth)
            })
            .sum::<f64>()
            * 60.0
            / stock.model.entry_feed_mm_min,
        slot_replay: slot.is_some(),
    })
}

/// A slot has four straight, exactly repeating XY legs. A
/// retained turn at greater depth sweeps each skipped turn's full stock
/// interval when the flute still reaches the stock top. The reused descent
/// column must be independently clear at the landing station.
fn slot_landing(entry: &[PathPoint], stock: &mut ClearedColumns, floor_z: f64) -> Option<usize> {
    const LEGS: usize = 4;
    let first = entry
        .windows(2)
        .take(MAX_ENTRY_PREFIX_CHORDS)
        .take_while(|p| {
            p[1].kind.is_entry() && p[0].xy() == p[1].xy() && stock.clear_entry_chord(p[0], p[1])
        })
        .count();
    let first_lap = entry.get(first..=first + LEGS)?;
    if first_lap[LEGS].xy() != first_lap[0].xy() {
        return None;
    }
    // The production chart may carry slight skew in an almost rectangular
    // slot. Identify its shape without using the chart axes. The later
    // complete-lap check still requires identical XY vertices.
    let legs = std::array::from_fn::<_, LEGS, _>(|i| sub(first_lap[i + 1].xy(), first_lap[i].xy()));
    let winding = dot(left(legs[0]), legs[1]).signum();
    if (0..LEGS).any(|i| {
        let a = legs[i];
        let b = legs[(i + 1) % LEGS];
        winding * dot(left(a), b) <= 0.0 || dot(a, b).abs() > 0.002 * (dot(a, a) * dot(b, b)).sqrt()
    }) {
        return None;
    }
    let complete = |lap: &[PathPoint]| {
        lap[LEGS].z_chart_depth > floor_z + FLOOR_TOL
            && lap[LEGS].z_chart_depth + stock.model.flute_length_mm
                > stock.model.blank_max[2] + FLOOR_TOL
            && lap.iter().zip(first_lap).all(|(p, q)| p.xy() == q.xy())
            && lap
                .windows(2)
                .all(|p| p[1].kind == MoveKind::Ramp && p[1].z_chart_depth < p[0].z_chart_depth)
    };
    let laps = (first
        ..entry
            .len()
            .saturating_sub(LEGS)
            .min(MAX_ENTRY_PREFIX_CHORDS))
        .step_by(LEGS)
        .take_while(|&i| complete(&entry[i..=i + LEGS]))
        .count();
    (1..laps)
        .rev()
        .take(MAX_SLOT_LANDING_CHECKS)
        .map(|lap| first + LEGS * lap)
        .find(|&i| stock.clear_slot_arrival(entry[i].xy(), entry[i].z_chart_depth))
}
