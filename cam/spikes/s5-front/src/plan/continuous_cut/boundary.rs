//! Pointwise geometric refutation for unresolved travel bands.
//!
//! A probe's stock membership can change only at a section edge or a
//! swept-capsule boundary. An occupied interval at a single travel station
//! is enough to disprove a whole-band load or climb certificate.

use super::{Index, Point, QUARTER_TURN, Refusal, Stock, Sweep, add, dot, left, scale, sub};

/// Measure the complete chord when the interval proof stops at a transition.
/// Each station uses the same fixed travel-band prefix as the main bound.
pub(super) fn chord_refusal(
    stock: &Stock,
    heading: Point,
    [from, to]: [Point; 2],
    first_unknown: Point,
    bands: usize,
    ceiling: f64,
) -> Option<Refusal> {
    const WITNESS_INTERVALS: usize = 16;
    let chord = sub(to, from);
    let unknown = (dot(sub(first_unknown, from), chord) / dot(chord, chord)).clamp(0.0, 1.0);
    let mut strongest = None;
    let mut max_lower_deg = 0.0;
    for t in (0..=WITNESS_INTERVALS)
        .rev()
        .map(|i| i as f64 / WITNESS_INTERVALS as f64)
        .chain([unknown, (unknown + 0.001).min(1.0)])
    {
        let band = (t * bands as f64 - 64.0 * f64::EPSILON * bands as f64)
            .ceil()
            .clamp(1.0, bands as f64) as usize;
        let passed = Sweep::new(
            from,
            super::lerp(from, to, (band - 1) as f64 / bands as f64),
        );
        let at = super::lerp(from, to, t);
        match refusal(stock, heading, passed, at, ceiling) {
            Some(failure @ Refusal::Load { lower_deg, .. }) if lower_deg > max_lower_deg => {
                max_lower_deg = lower_deg;
                strongest = Some(failure);
            }
            Some(failure @ Refusal::Direction { .. }) if strongest.is_none() => {
                strongest = Some(failure);
            }
            _ => {}
        }
    }
    strongest
}

fn refusal(
    stock: &Stock,
    heading: Point,
    passed: Sweep,
    at: Point,
    ceiling: f64,
) -> Option<Refusal> {
    let section = &stock.section;
    let radius = section.radius;
    let guard = section.roundoff * 64.0;
    let lateral = left(heading);
    let frame = |p| [dot(sub(p, at), heading), dot(sub(p, at), lateral)];
    let express = |s: Sweep| Sweep::new(frame(s.a), frame(s.b));
    let active: Vec<_> = nearby(stock, at, radius + guard, passed)
        .map(express)
        .collect();
    let walls: Vec<_> = [&section.stock, &section.removable, &section.protected]
        .into_iter()
        .flat_map(|region| region.edges.iter().copied())
        .filter(|s| s.distance_squared(at) <= (radius + guard).powi(2))
        .map(express)
        .collect();
    let angle_guard = 4.0 * (guard / radius).sqrt();
    let mut live = Vec::new();
    for probe in [radius, radius * (1.0 - 1.0 / 64.0)] {
        let mut events = vec![-QUARTER_TURN, QUARTER_TURN];
        for &edge in &walls {
            edge_events(&mut events, edge, probe, 0.0);
        }
        let material = intervals(events, probe, angle_guard, |rim| {
            let world = add(at, add(scale(heading, rim[0]), scale(lateral, rim[1])));
            section.stock.membership(world, guard) == Some(true)
                && section.removable.membership(world, guard) == Some(true)
                && section.protected.membership(world, guard) == Some(false)
        });
        if material.is_empty() {
            continue;
        }
        let clear = union(
            active
                .iter()
                .flat_map(|&cap| capsule_angles(cap, probe, radius + guard, -angle_guard))
                .collect(),
        );
        for (a, b) in material {
            let mut start = a;
            for &(lo, hi) in clear.iter().skip_while(|&span| span.1 <= a) {
                if lo >= b {
                    break;
                }
                if lo > start {
                    live.push((start, lo));
                }
                start = start.max(hi);
                if start >= b {
                    break;
                }
            }
            if start < b {
                live.push((start, b));
            }
        }
    }
    let mut load = [0.0_f64; 2];
    for (a, b) in union(live) {
        tally_gap(&mut load, a, b);
    }
    let [right, left] = load;
    if right > ceiling + angle_guard {
        Some(Refusal::Load {
            at,
            lower_deg: (right - angle_guard).to_degrees(),
        })
    } else if left > angle_guard {
        Some(Refusal::Direction { at })
    } else {
        None
    }
}

fn push_event(events: &mut Vec<f64>, angle: f64) {
    let angle =
        (angle + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    if angle.abs() < QUARTER_TURN {
        events.push(angle);
    }
}

fn circle_events(events: &mut Vec<f64>, centre: Point, probe: f64, radius: f64) {
    let d = dot(centre, centre).sqrt();
    if d <= (probe - radius).abs() || d >= probe + radius {
        return;
    }
    let base = centre[1].atan2(centre[0]);
    let spread = (((probe - radius) * (probe + radius) + d * d) / (2.0 * probe * d))
        .clamp(-1.0, 1.0)
        .acos();
    push_event(events, base - spread);
    push_event(events, base + spread);
}

fn edge_events(events: &mut Vec<f64>, edge: Sweep, probe: f64, offset: f64) {
    let length = edge.length_squared.sqrt();
    if length == 0.0 {
        return;
    }
    let tangent = scale(edge.heading, length.recip());
    let normal = left(tangent);
    let height = dot(edge.a, normal) + offset;
    if height.abs() >= probe {
        return;
    }
    let base = normal[1].atan2(normal[0]);
    let spread = (height / probe).acos();
    // Keep both intersections with the supporting line. Extra events past
    // a segment endpoint simply partition an interval with constant stock.
    push_event(events, base - spread);
    push_event(events, base + spread);
}

/// The same convex capsule must cover a rim angle at both ends of a
/// travel interval. Then it covers that angle throughout the interval.
/// Union those certified angular intervals before counting possible load.
pub(super) fn upper_bound(
    stock: &Stock,
    heading: Point,
    passed: Sweep,
    a: Point,
    b: Point,
) -> [f64; 2] {
    let section = &stock.section;
    let radius = section.radius;
    let guard = section.roundoff * 64.0;
    let middle = super::lerp(a, b, 0.5);
    let travel = super::vector_length(sub(b, a));
    let caps: Vec<_> = nearby(stock, middle, radius + travel * 0.5 + guard, passed).collect();

    let mut clear = [Vec::new(), Vec::new()];
    let mut bounds = [0.0_f64; 2];
    for (index, probe) in [radius, radius * (1.0 - 1.0 / 64.0)]
        .into_iter()
        .enumerate()
    {
        for &cap in &caps {
            let first = covered_angles(cap, a, heading, probe, radius, guard);
            if first.is_empty() {
                continue;
            }
            let last = covered_angles(cap, b, heading, probe, radius, guard);
            for &(start, end) in &first {
                clear[index].extend(last.iter().filter_map(|&(from, to)| {
                    let covered = (start.max(from), end.min(to));
                    (covered.0 < covered.1).then_some(covered)
                }));
            }
        }
    }
    // Stock seen on either probe contributes to load. Only the intersection
    // of the two guaranteed-clear sets can be subtracted.
    let [first, second] = clear.map(union);
    let (mut i, mut j) = (0, 0);
    let mut end = -QUARTER_TURN;
    while let (Some(&(a, b)), Some(&(c, d))) = (first.get(i), second.get(j)) {
        let start = a.max(c);
        let stop = b.min(d);
        if stop > start {
            tally_gap(&mut bounds, end, start);
            end = stop;
        }
        i += usize::from(b <= d);
        j += usize::from(d <= b);
    }
    tally_gap(&mut bounds, end, QUARTER_TURN);
    bounds.map(|angle| {
        if angle == 0.0 {
            0.0
        } else {
            angle + 64.0 * f64::EPSILON
        }
    })
}

fn covered_angles(
    sweep: Sweep,
    station: Point,
    heading: Point,
    probe: f64,
    radius: f64,
    guard: f64,
) -> Vec<(f64, f64)> {
    if station == sweep.a || station == sweep.b {
        return vec![(-QUARTER_TURN, QUARTER_TURN)];
    }
    let lateral = left(heading);
    let frame = |p| [dot(sub(p, station), heading), dot(sub(p, station), lateral)];
    let local = Sweep::new(frame(sweep.a), frame(sweep.b));
    capsule_angles(local, probe, radius - guard, 4.0 * (guard / radius).sqrt())
}

fn nearby(
    stock: &Stock,
    centre: Point,
    pad: f64,
    passed: Sweep,
) -> impl Iterator<Item = Sweep> + '_ {
    let radius = stock.section.radius;
    let [lo, hi] =
        [centre.map(|v| v - pad), centre.map(|v| v + pad)].map(|p| Index::cell(p, radius));
    let prefix = &*stock.prefix;
    let mut ids: Vec<_> = (lo[1]..=hi[1])
        .flat_map(|y| (lo[0]..=hi[0]).filter_map(move |x| prefix.bins.get(&[x, y])))
        .flatten()
        .copied()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let outer_squared = (pad + radius).powi(2);
    ids.into_iter()
        .map(|i| prefix.sweeps[i])
        .chain(stock.pending.iter().copied())
        .chain([passed])
        .filter(move |cap| cap.distance_squared(centre) <= outer_squared)
}

fn capsule_angles(sweep: Sweep, probe: f64, radius: f64, pad: f64) -> Vec<(f64, f64)> {
    let mut events = vec![-QUARTER_TURN, QUARTER_TURN];
    circle_events(&mut events, sweep.a, probe, radius);
    circle_events(&mut events, sweep.b, probe, radius);
    edge_events(&mut events, sweep, probe, radius);
    edge_events(&mut events, sweep, probe, -radius);
    intervals(events, probe, pad, |rim| {
        sweep.distance_squared(rim) <= radius * radius
    })
}

fn intervals(
    mut events: Vec<f64>,
    probe: f64,
    pad: f64,
    contains: impl Fn(Point) -> bool,
) -> Vec<(f64, f64)> {
    events.sort_unstable_by(f64::total_cmp);
    union(
        events
            .windows(2)
            .filter_map(|angles| {
                let [a, b] = [angles[0], angles[1]];
                let (sine, cosine) = ((a + b) * 0.5).sin_cos();
                (a < b && contains([probe * cosine, probe * sine])).then_some((a, b))
            })
            .collect(),
    )
    .into_iter()
    .filter_map(|(a, b)| {
        let a = if a == -QUARTER_TURN {
            a
        } else {
            (a + pad).max(-QUARTER_TURN)
        };
        let b = if b == QUARTER_TURN {
            b
        } else {
            (b - pad).min(QUARTER_TURN)
        };
        (a < b).then_some((a, b))
    })
    .collect()
}

fn union(mut angles: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    angles.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut result: Vec<(f64, f64)> = Vec::new();
    for (a, b) in angles {
        if let Some(last) = result.last_mut().filter(|last| a <= last.1) {
            last.1 = last.1.max(b);
        } else {
            result.push((a, b));
        }
    }
    result
}

fn tally_gap(bounds: &mut [f64; 2], a: f64, b: f64) {
    bounds[0] += (b.min(0.0) - a).max(0.0);
    bounds[1] += (b - a.max(0.0)).max(0.0);
}
