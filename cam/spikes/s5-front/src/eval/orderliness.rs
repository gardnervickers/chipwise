//! Path-order measurements on the independent section replay.
use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::section::{
    ExceptionKind, LeadTag, Level, MoveKind, PassFamily, PassTag, PathException, Point, segments,
};

use super::{
    Frame, dot, leads,
    motion::{EPS, Motion, lerp},
};

const NEIGHBOUR_STEPS: f64 = 1.5;
const SPACING_CV_LIMIT: f64 = 0.15;
const PARALLELISM_LIMIT_DEG: f64 = 10.0;
const MONOTONICITY_MIN: f64 = 0.9;
const LEAD_JUMP_DEG: f64 = 15.0;
pub(super) const HEADING_BREAK_DEG: f64 = 30.0;
const FED_AIR_LIMIT: f64 = 0.05;

#[derive(Default, Serialize)]
pub(crate) struct Details {
    pub passes: Vec<MeasuredPass>,
    pub regions: Vec<Region>,
    pub neighbour_p95_deg: Option<f64>,
    pub neighbour_p95_mod_180_deg: Option<f64>,
    pub neighbour_chords: usize,
    pub cutting_chords: usize,
    pub worst_spacing_cv: Option<f64>,
    pub monotonicity: Option<f64>,
    pub adjacent_pairs: usize,
    pub consecutive_pairs: usize,
    pub early_region_switches: Vec<Event>,
    pub pattern_count: usize,
    pub untagged_passes: usize,
    pub non_tangent_leads: Vec<Event>,
    pub inconsistent_leads: Vec<Event>,
    pub lead_count: usize,
    pub smoothness_p99_deg_per_mm: Option<f64>,
    pub heading_jumps: Vec<Event>,
    pub cut_crossings: usize,
    pub geometric_cut_crossings: usize,
    #[serde(flatten)]
    family_crossings: Option<leads::FamilyCrossings>,
    pub tiny_moves: Vec<Event>,
    pub tiny_move_count: usize,
    pub tiny_moves_mm: f64,
    pub short_family_passes: Vec<Event>,
    pub short_family_pass_count: usize,
    pub fed_air: Vec<Event>,
    pub fed_air_count: usize,
    pub fed_air_mm: f64,
    pub fed_mm: f64,
    pub fed_air_share: f64,
    pub below_5_deg_share: f64,
    pub exceptions: Vec<PathException>,
    pub gate_misses: Vec<&'static str>,
}

impl Details {
    pub(super) fn map_output(&mut self, frame: Frame) {
        let scale = frame.mm_per_unit;
        for pass in &mut self.passes {
            pass.start = frame.world(pass.start);
            pass.cutting_mm *= scale;
        }
        for region in &mut self.regions {
            for mean in [
                &mut region.spacing_mean_mm,
                &mut region.first_pass_stock_distance_mean_mm,
            ]
            .into_iter()
            .flatten()
            {
                *mean *= scale;
            }
            region.median_pass_mm *= scale;
        }
        for event in self
            .early_region_switches
            .iter_mut()
            .chain(&mut self.non_tangent_leads)
            .chain(&mut self.inconsistent_leads)
            .chain(&mut self.heading_jumps)
            .chain(&mut self.tiny_moves)
            .chain(&mut self.short_family_passes)
            .chain(&mut self.fed_air)
        {
            event.at = frame.world(event.at);
            event.length_mm *= scale;
        }
        self.tiny_moves_mm *= scale;
        self.fed_air_mm *= scale;
        self.fed_mm *= scale;
        if let Some(value) = &mut self.smoothness_p99_deg_per_mm {
            *value /= scale;
        }
    }
}

#[derive(Serialize)]
pub(crate) struct MeasuredPass {
    pub first_chord: usize,
    pub last_chord: usize,
    pub start: Point,
    region: usize,
    family: PassFamily,
    inferred_family: bool,
    cutting_mm: f64,
}

#[derive(Serialize)]
pub(crate) struct Region {
    region: usize,
    passes: usize,
    families: Vec<PassFamily>,
    first_pass_stock_distance_mean_mm: Option<f64>,
    spacing_mean_mm: Option<f64>,
    spacing_cv: Option<f64>,
    spacing_samples: usize,
    spacing_over_radial_width_cv: Option<f64>,
    spacing_over_radial_width_samples: usize,
    excluded_trimmed_samples: usize,
    median_pass_mm: f64,
}

#[derive(Serialize)]
pub(crate) struct Event {
    pub at: Point,
    pub length_mm: f64,
    first_chord: usize,
    last_chord: usize,
    exception: Option<usize>,
}

impl Event {
    fn new(
        at: Point,
        length_mm: f64,
        first: usize,
        last: usize,
        kind: ExceptionKind,
        exceptions: &[PathException],
    ) -> Self {
        Self {
            at,
            length_mm,
            first_chord: first,
            last_chord: last,
            exception: exception_for(exceptions, kind, first, last),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct FedChord {
    pub start: f64,
    pub end: f64,
    pub low_mm: f64,
    pub radial_width: f64,
}

#[derive(Clone, Copy)]
struct Chord {
    a: Point,
    b: Point,
}

impl Chord {
    fn distance2(self, point: Point) -> f64 {
        let direction = delta(self.a, self.b);
        let len2 = dot(direction, direction);
        let t = if len2 > 0.0 {
            (dot(delta(self.a, point), direction) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let d = delta(point, lerp(self.a, self.b, t));
        dot(d, d)
    }

    fn heading(self) -> Point {
        delta(self.a, self.b)
    }
}

struct ChordIndex {
    min: Point,
    max: Point,
    node: ChordNode,
}

enum ChordNode {
    Leaf(Vec<Chord>),
    Branch(Box<ChordIndex>, Box<ChordIndex>),
}

impl ChordIndex {
    fn new(mut chords: Vec<Chord>) -> Self {
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for chord in &chords {
            for axis in 0..2 {
                min[axis] = min[axis].min(chord.a[axis]).min(chord.b[axis]);
                max[axis] = max[axis].max(chord.a[axis]).max(chord.b[axis]);
            }
        }
        let node = if chords.len() <= 8 {
            ChordNode::Leaf(chords)
        } else {
            let axis = usize::from(max[1] - min[1] > max[0] - min[0]);
            chords.sort_by(|a, b| (a.a[axis] + a.b[axis]).total_cmp(&(b.a[axis] + b.b[axis])));
            let right = chords.split_off(chords.len() / 2);
            ChordNode::Branch(Box::new(Self::new(chords)), Box::new(Self::new(right)))
        };
        Self { min, max, node }
    }

    fn bound(&self, point: Point) -> f64 {
        (0..2)
            .map(|i| {
                (self.min[i] - point[i])
                    .max(point[i] - self.max[i])
                    .max(0.0)
                    .powi(2)
            })
            .sum()
    }

    fn nearest(&self, point: Point, heading: Option<Point>, best: &mut (f64, Option<Chord>)) {
        if self.bound(point) > best.0 {
            return;
        }
        match &self.node {
            ChordNode::Leaf(chords) => {
                for &chord in chords {
                    let distance = chord.distance2(point);
                    if distance < best.0
                        || (distance == best.0
                            && heading.zip(best.1).is_some_and(|(heading, prior)| {
                                turn(heading, chord.heading()).abs()
                                    < turn(heading, prior.heading()).abs()
                            }))
                    {
                        *best = (distance, Some(chord));
                    }
                }
            }
            ChordNode::Branch(a, b) => {
                let (first, second) = if a.bound(point) <= b.bound(point) {
                    (a, b)
                } else {
                    (b, a)
                };
                first.nearest(point, heading, best);
                second.nearest(point, heading, best);
            }
        }
    }
}

#[derive(Default)]
struct Moments {
    count: usize,
    mean: f64,
    sum_deviation2: f64,
}

impl Moments {
    fn push(&mut self, value: f64) {
        self.count += 1;
        let delta = value - self.mean;
        self.mean += delta / self.count as f64;
        self.sum_deviation2 += delta * (value - self.mean);
    }

    fn mean(&self) -> Option<f64> {
        (self.count > 0).then_some(self.mean)
    }

    fn cv(&self) -> Option<f64> {
        (self.count > 0).then(|| {
            if self.mean <= EPS {
                0.0
            } else {
                (self.sum_deviation2 / self.count as f64).max(0.0).sqrt() / self.mean
            }
        })
    }
}

fn delta(a: Point, b: Point) -> Point {
    [b[0] - a[0], b[1] - a[1]]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn turn(a: Point, b: Point) -> f64 {
    cross(a, b).atan2(dot(a, b)).to_degrees()
}

fn quantile(mut values: Vec<f64>, fraction: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    Some(values[((fraction * values.len() as f64).ceil() as usize).max(1) - 1])
}

fn exception_for(
    exceptions: &[PathException],
    kind: ExceptionKind,
    first: usize,
    last: usize,
) -> Option<usize> {
    exceptions.iter().position(|exception| {
        exception.kind == kind && exception.first_chord <= first && exception.last_chord >= last
    })
}

struct CutPass {
    cuts: Vec<usize>,
    index: ChordIndex,
    connecting: Option<ChordIndex>,
}

fn positive_component(contours: &[Vec<Point>], at: Point) -> usize {
    let mut best = (f64::INFINITY, 0);
    let mut nearest = (f64::INFINITY, 0);
    for (index, contour) in contours.iter().enumerate() {
        let edges = segments(std::slice::from_ref(contour));
        let area = edges.clone().map(|(a, b)| cross(a, b)).sum::<f64>();
        if area <= 0.0 {
            continue;
        }
        let mut inside = false;
        for (a, b) in edges {
            if (a[1] > at[1]) != (b[1] > at[1])
                && lerp(a, b, (at[1] - a[1]) / (b[1] - a[1]))[0] > at[0]
            {
                inside = !inside;
            }
            let distance = (Chord { a, b }).distance2(at);
            if distance < nearest.0 {
                nearest = (distance, index);
            }
        }
        if inside && area < best.0 {
            best = (area, index);
        }
    }
    if best.0.is_finite() {
        best.1
    } else {
        nearest.1
    }
}

fn region_for(level: &Level, at: Point) -> usize {
    // A legal-centre island may carry separate rest-stock islands, even
    // when the cleared space between them is connected.
    let section = &level.section;
    let centre = positive_component(&section.centre_domain_polylines, at);
    let stock = positive_component(&section.removable_polylines, at);
    centre * section.removable_polylines.len().max(1) + stock
}

fn inferred_family(chords: &[Chord], radius: f64) -> PassFamily {
    let turns: Vec<_> = chords
        .windows(2)
        .map(|c| turn(c[0].heading(), c[1].heading()))
        .collect();
    let signed = turns.iter().sum::<f64>();
    let magnitude = turns.iter().map(|angle| angle.abs()).sum::<f64>();
    let [x, y] = delta(chords[0].a, chords.last().unwrap().b);
    if signed.abs() >= 270.0 && x.hypot(y) < radius * 0.1 {
        PassFamily::OffsetRing
    } else if signed.abs() >= 270.0 && magnitude - signed.abs() < 45.0 {
        PassFamily::Spiral
    } else if magnitude < 15.0 {
        PassFamily::OneWayOffset
    } else {
        PassFamily::Unclassified
    }
}

fn valid_pass_tags(motions: &[Motion], tags: &[PassTag]) -> bool {
    tags.iter().all(|tag| {
        tag.first_chord > 0
            && tag.first_chord <= tag.last_chord
            && motions
                .last()
                .is_some_and(|m| tag.last_chord <= m.chord_index)
    })
}

pub(super) fn sliver_checkpoints(
    level: &Level,
    motions: &[Motion],
    tags: &[PassTag],
    spike: bool,
) -> Result<Vec<[usize; 2]>, String> {
    if !valid_pass_tags(motions, tags) {
        return Err("invalid pass tag chord range".into());
    }
    // Only the active interval is used for pass grouping. Its load score
    // does not affect where the chronological stock snapshots belong.
    let fed: Vec<_> = motions
        .iter()
        .map(|motion| {
            let (start, end) = motion.active_interval(level.depth)?;
            (motion.kind.is_cut_pass() && motion.planar * (end - start) > EPS).then_some(FedChord {
                start,
                end,
                low_mm: 0.0,
                radial_width: 0.0,
            })
        })
        .collect();
    let mut details = Details::default();
    collect_passes(level, motions, &fed, tags, spike, &mut details);
    Ok(details
        .passes
        .into_iter()
        .map(|pass| [pass.first_chord, pass.last_chord])
        .collect())
}

fn collect_passes(
    level: &Level,
    motions: &[Motion],
    fed: &[Option<FedChord>],
    tags: &[PassTag],
    spike: bool,
    details: &mut Details,
) -> Vec<CutPass> {
    let mut tagged = vec![None; motions.last().map_or(0, |motion| motion.chord_index + 1)];
    for (id, tag) in tags.iter().enumerate() {
        tagged[tag.first_chord..=tag.last_chord].fill(Some((id, tag.family)));
    }
    let mut passes = Vec::new();
    let mut cursor = 0;
    while cursor < motions.len() {
        if !motions[cursor].kind.is_cut_pass() || fed[cursor].is_none() {
            cursor += 1;
            continue;
        }
        let first = cursor;
        let tag = tagged[motions[first].chord_index];
        let mut chords = Vec::new();
        let mut cuts = Vec::new();
        let mut connecting = Vec::new();
        let mut cutting_mm = 0.0;
        while let Some(motion) = motions.get(cursor)
            && tagged[motion.chord_index] == tag
        {
            let Some(active) = fed[cursor].filter(|_| motion.kind.is_cut_pass()) else {
                if tag.is_some()
                    && motion.is_planar_at(level.depth)
                    && matches!(motion.kind, MoveKind::Link | MoveKind::Rapid)
                {
                    connecting.push(Chord {
                        a: motion.from,
                        b: motion.to,
                    });
                    cursor += 1;
                    continue;
                }
                break;
            };
            if cursor > first && active.start > EPS {
                break;
            }
            let chord = Chord {
                a: motion.point(active.start),
                b: motion.point(active.end),
            };
            chords.push(chord);
            cuts.push(cursor);
            cutting_mm += motion.planar * (active.end - active.start);
            cursor += 1;
            if active.end < 1.0 - EPS {
                break;
            }
        }
        let start = chords[0].a;
        let last = *cuts.last().unwrap();
        let (family, inferred_family) = match tag {
            Some((_, family)) => (family, false),
            None if spike => (PassFamily::Unclassified, false),
            None => (inferred_family(&chords, level.tool_radius), true),
        };
        details.untagged_passes += usize::from(tag.is_none());
        let region = region_for(level, chords[chords.len() / 2].a);
        details.passes.push(MeasuredPass {
            first_chord: motions[first].chord_index,
            last_chord: motions[last].chord_index,
            start,
            region,
            family,
            inferred_family,
            cutting_mm,
        });
        passes.push(CutPass {
            cuts,
            index: ChordIndex::new(chords),
            connecting: (!connecting.is_empty()).then(|| ChordIndex::new(connecting)),
        });
    }
    passes
}

fn measure_regions(
    level: &Level,
    motions: &[Motion],
    fed: &[Option<FedChord>],
    passes: &[CutPass],
    exceptions: &[PathException],
    details: &mut Details,
) {
    let mut groups = BTreeMap::<_, Vec<usize>>::new();
    for (index, pass) in details.passes.iter().enumerate() {
        groups.entry(pass.region).or_default().push(index);
    }
    let stock = ChordIndex::new(
        segments(&level.section.stock_polylines)
            .map(|(a, b)| Chord { a, b })
            .collect(),
    );
    let mut parallelism = Vec::new();
    let mut folded_parallelism = Vec::new();
    let max_distance2 = (NEIGHBOUR_STEPS * level.stepover).powi(2);
    let sampling_pitch = level.tool_radius / 16.0;
    for (region, members) in groups {
        let mut spacing = Moments::default();
        let mut spacing_over_radial_width = Moments::default();
        let min_width = level.tool_radius * (1.0 - (0.5 * level.max_engagement_rad).cos());
        let mut excluded_trimmed_samples = 0;
        let mut first_stock_distance = Moments::default();
        let mut families = BTreeSet::new();
        let mut regular_families = BTreeSet::new();
        let mut lengths: Vec<_> = members
            .iter()
            .map(|&i| details.passes[i].cutting_mm)
            .collect();
        lengths.sort_unstable_by(f64::total_cmp);
        let median = 0.5 * (lengths[(lengths.len() - 1) / 2] + lengths[lengths.len() / 2]);
        for (position, &i) in members.iter().enumerate() {
            let pass = &details.passes[i];
            let geometry = &passes[i];
            families.insert(pass.family);
            if exception_for(
                exceptions,
                ExceptionKind::Family,
                pass.first_chord,
                pass.last_chord,
            )
            .is_none()
            {
                regular_families.insert(pass.family);
            }
            if members.len() > 1 && pass.cutting_mm < 0.25 * median {
                details.short_family_passes.push(Event::new(
                    pass.start,
                    pass.cutting_mm,
                    pass.first_chord,
                    pass.last_chord,
                    ExceptionKind::ShortFamilyPass,
                    exceptions,
                ));
            }

            let previous = position.checked_sub(1).map(|pos| members[pos]);
            let adjacent = [i.checked_sub(1), (i + 1 < passes.len()).then_some(i + 1)];
            let mut neighbour_pair = false;
            let pass_pitch = sampling_pitch.min(pass.cutting_mm);
            let mut next_sample = 0.5 * pass_pitch;
            let mut distance_along = 0.0;
            for &index in &geometry.cuts {
                let motion = &motions[index];
                let active = fed[index].unwrap();
                let at = motion.point((active.start + active.end) * 0.5);
                let mut nearest = (max_distance2 + EPS, None);
                for other in adjacent.into_iter().flatten() {
                    passes[other]
                        .index
                        .nearest(at, Some(motion.heading()), &mut nearest);
                }
                if let Some(chord) = nearest.1 {
                    let angle = turn(motion.heading(), chord.heading()).abs();
                    parallelism.push(angle);
                    folded_parallelism.push(angle.min(180.0 - angle));
                }
                details.cutting_chords += 1;

                let length = motion.planar * (active.end - active.start);
                let reference = previous.map_or(&stock, |other| &passes[other].index);
                let trimmed = exception_for(
                    exceptions,
                    ExceptionKind::TrimmedEnd,
                    motion.chord_index,
                    motion.chord_index,
                )
                .is_some();
                while next_sample < distance_along + length {
                    let fraction = ((next_sample - distance_along) / length).clamp(0.0, 1.0);
                    next_sample += pass_pitch;
                    let point = motion.point(active.start + (active.end - active.start) * fraction);
                    let mut nearest = (f64::INFINITY, None);
                    reference.nearest(point, None, &mut nearest);
                    if let Some(connecting) =
                        previous.and_then(|other| passes[other].connecting.as_ref())
                    {
                        connecting.nearest(point, None, &mut nearest);
                    }
                    if nearest.1.is_none() {
                        continue;
                    }
                    let distance = nearest.0.sqrt();
                    if previous.is_none() {
                        first_stock_distance.push(distance);
                    } else {
                        neighbour_pair |= nearest.0 <= max_distance2;
                        if trimmed {
                            excluded_trimmed_samples += 1;
                        } else {
                            spacing.push(distance);
                            if active.radial_width >= min_width {
                                spacing_over_radial_width.push(distance / active.radial_width);
                            }
                        }
                    }
                }
                distance_along += length;
            }
            if previous.is_some() {
                details.consecutive_pairs += 1;
                details.adjacent_pairs += usize::from(neighbour_pair);
            }
            if i + 1 < passes.len()
                && details.passes[i + 1].region != region
                && position + 1 < members.len()
            {
                let next = &details.passes[i + 1];
                details.early_region_switches.push(Event::new(
                    next.start,
                    0.0,
                    next.first_chord,
                    next.first_chord,
                    ExceptionKind::RegionSwitch,
                    exceptions,
                ));
            }
        }
        let cv = spacing.cv();
        details.worst_spacing_cv = details
            .worst_spacing_cv
            .into_iter()
            .chain(cv)
            .reduce(f64::max);
        details.pattern_count += families.len();
        if regular_families.len() > 1 {
            push_miss(&mut details.gate_misses, "pattern count");
        }
        details.regions.push(Region {
            region,
            passes: members.len(),
            families: families.into_iter().collect(),
            first_pass_stock_distance_mean_mm: first_stock_distance.mean(),
            spacing_mean_mm: spacing.mean(),
            spacing_cv: cv,
            spacing_samples: spacing.count,
            spacing_over_radial_width_cv: spacing_over_radial_width.cv(),
            spacing_over_radial_width_samples: spacing_over_radial_width.count,
            excluded_trimmed_samples,
            median_pass_mm: median,
        });
    }
    details.neighbour_chords = parallelism.len();
    details.neighbour_p95_deg = quantile(parallelism, 0.95);
    details.neighbour_p95_mod_180_deg = quantile(folded_parallelism, 0.95);
    details.monotonicity = (details.consecutive_pairs > 0)
        .then(|| details.adjacent_pairs as f64 / details.consecutive_pairs as f64);
}

fn measure_smoothness(
    motions: &[Motion],
    fed: &[Option<FedChord>],
    exceptions: &[PathException],
    details: &mut Details,
) {
    let mut weighted_smoothness = Vec::new();
    for (pair, active) in motions.windows(2).zip(fed.windows(2)) {
        let [Some(a), Some(b)] = active else { continue };
        let [last, motion] = pair else { unreachable!() };
        if !last.kind.is_cut_pass()
            || !motion.kind.is_cut_pass()
            || a.end < 1.0 - EPS
            || b.start > EPS
        {
            continue;
        }
        let angle = turn(last.heading(), motion.heading()).abs();
        let length = 0.5 * (last.planar * (a.end - a.start) + motion.planar * (b.end - b.start));
        weighted_smoothness.push((angle / length, length));
        if angle > HEADING_BREAK_DEG {
            details.heading_jumps.push(Event::new(
                motion.from,
                length,
                motion.chord_index,
                motion.chord_index,
                ExceptionKind::Corner,
                exceptions,
            ));
        }
    }
    let target = weighted_smoothness
        .iter()
        .map(|&(_, length)| length)
        .sum::<f64>()
        * 0.99;
    weighted_smoothness.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut length = 0.0;
    details.smoothness_p99_deg_per_mm =
        weighted_smoothness.into_iter().find_map(|(angle, weight)| {
            length += weight;
            (length >= target).then_some(angle)
        });
}

fn measure_leads(
    level: &Level,
    motions: &[Motion],
    fed: &[Option<FedChord>],
    lead_tags: &[LeadTag],
    exceptions: &[PathException],
    details: &mut Details,
) {
    let radius = level.tool_radius;
    let mut cursor = 0;
    while cursor < motions.len() {
        let tag = lead_tags
            .iter()
            .find(|tag| tag.first_chord == motions[cursor].chord_index);
        let first = cursor;
        if let Some(tag) = tag {
            while motions
                .get(cursor)
                .is_some_and(|m| m.chord_index <= tag.last_chord)
            {
                cursor += 1;
            }
        } else if motions[cursor].kind == MoveKind::Lead && fed[cursor].is_some() {
            while motions.get(cursor).is_some_and(|m| {
                m.kind == MoveKind::Lead
                    && !lead_tags.iter().any(|tag| tag.first_chord == m.chord_index)
            }) && fed[cursor].is_some()
            {
                cursor += 1;
            }
        } else {
            cursor += 1;
            continue;
        }
        let last = cursor - 1;
        let leads = &motions[first..cursor];
        let a = leads[0].from;
        let b = leads[leads.len() / 2].from;
        let c = leads.last().unwrap().to;
        let length = leads.iter().map(|m| m.planar).sum();
        let event = || {
            Event::new(
                a,
                length,
                motions[first].chord_index,
                motions[last].chord_index,
                ExceptionKind::Lead,
                exceptions,
            )
        };
        details.lead_count += 1;
        let beside_cut = |index: usize| {
            fed.get(index).is_some_and(Option::is_some)
                && motions.get(index).is_some_and(|m| {
                    m.kind.is_cut_pass()
                        || (tag.is_some()
                            && m.kind == MoveKind::Link
                            && m.is_planar_at(level.depth))
                })
        };
        let incoming = first.checked_sub(1).filter(|&index| beside_cut(index));
        let outgoing = beside_cut(cursor).then_some(cursor);
        if incoming.is_none() && outgoing.is_none()
            || incoming.is_some_and(|i| {
                turn(motions[i].heading(), leads[0].heading()).abs() > LEAD_JUMP_DEG
            })
            || outgoing.is_some_and(|i| {
                turn(leads.last().unwrap().heading(), motions[i].heading()).abs() > LEAD_JUMP_DEG
            })
        {
            details.non_tangent_leads.push(event());
        }
        let u = delta(a, b);
        let v = delta(a, c);
        let denom = 2.0 * cross(u, v);
        let circular = if denom.abs() > EPS {
            let u2 = dot(u, u);
            let v2 = dot(v, v);
            let centre = [
                a[0] + (u2 * v[1] - v2 * u[1]) / denom,
                a[1] + (v2 * u[0] - u2 * v[0]) / denom,
            ];
            let error = |point| {
                let [x, y] = delta(centre, point);
                (x.hypot(y) - radius).abs()
            };
            error(a) <= 0.05 * radius && leads.iter().all(|m| error(m.to) <= 0.05 * radius)
        } else {
            false
        };
        if !circular {
            details.inconsistent_leads.push(event());
        }
    }
}

fn measure_fed(
    motions: &[Motion],
    fed: &[Option<FedChord>],
    radius: f64,
    exceptions: &[PathException],
    details: &mut Details,
) {
    let mut cursor = 0;
    let mut total_low = 0.0;
    while cursor < motions.len() {
        let Some(active) = fed[cursor] else {
            cursor += 1;
            continue;
        };
        let first = cursor;
        let mut last = cursor;
        let mut length = motions[cursor].length() * (active.end - active.start);
        let mut low_length = active.low_mm;
        cursor += 1;
        while let Some(Some(active)) = fed.get(cursor) {
            if active.start > EPS
                || fed[last].unwrap().end < 1.0 - EPS
                || turn(motions[last].heading(), motions[cursor].heading()).abs()
                    > HEADING_BREAK_DEG
            {
                break;
            }
            length += motions[cursor].length() * (active.end - active.start);
            low_length += active.low_mm;
            last = cursor;
            cursor += 1;
        }
        let mid = motions[(first + last) / 2].point(0.5);
        let start = motions[first].chord_index;
        let end = motions[last].chord_index;
        details.fed_mm += length;
        total_low += low_length;
        if length < 6.0 * radius {
            details.tiny_moves_mm += length;
            details.tiny_moves.push(Event::new(
                mid,
                length,
                start,
                end,
                ExceptionKind::TinyMove,
                exceptions,
            ));
        }
        if low_length > 0.5 * length {
            details.fed_air_mm += length;
            details.fed_air.push(Event {
                at: mid,
                length_mm: length,
                first_chord: start,
                last_chord: end,
                exception: None,
            });
        }
    }
    if details.fed_mm > 0.0 {
        details.fed_air_share = details.fed_air_mm / details.fed_mm;
        details.below_5_deg_share = total_low / details.fed_mm;
    }
}

fn measure_family_crossings(
    level: &Level,
    motions: &[Motion],
    passes: &[CutPass],
    measured: &[MeasuredPass],
    lead_tags: &[LeadTag],
) -> leads::FamilyCrossings {
    use leads::CrossingRole;

    let mut roles = vec![CrossingRole::Transit; motions.len()];
    for (pass, (geometry, measured)) in passes.iter().zip(measured).enumerate() {
        for &index in &geometry.cuts {
            roles[index] = CrossingRole::Cut {
                pass,
                family: measured.family,
            };
        }
    }
    let mut chords: Vec<_> = motions
        .iter()
        .zip(roles)
        .filter(|(motion, _)| motion.is_planar_at(level.depth))
        .map(|(motion, role)| {
            let chord = motion.chord_index;
            let tag = lead_tags.partition_point(|tag| tag.last_chord < chord);
            let is_lead = motion.kind == MoveKind::Lead
                || lead_tags
                    .get(tag)
                    .is_some_and(|tag| tag.first_chord <= chord);
            (if is_lead { CrossingRole::Lead } else { role }, motion)
        })
        .collect();
    leads::family_crossings(&mut chords)
}

fn push_miss(misses: &mut Vec<&'static str>, miss: &'static str) {
    if !misses.contains(&miss) {
        misses.push(miss);
    }
}

pub(super) fn measure(
    level: &Level,
    motions: &[Motion],
    fed: &[Option<FedChord>],
    tags: &[PassTag],
    lead_tags: &[LeadTag],
    exceptions: &[PathException],
    loaded_chords: &mut [&Motion],
    spike: bool,
) -> Result<Details, String> {
    let validate_range = |first, last| {
        first > 0 && first <= last && motions.last().is_some_and(|m| last <= m.chord_index)
    };
    if !valid_pass_tags(motions, tags) {
        return Err("invalid pass tag chord range".into());
    }
    if exceptions
        .iter()
        .any(|e| !validate_range(e.first_chord, e.last_chord) || e.reason.trim().is_empty())
    {
        return Err("invalid orderliness exception chord range or empty reason".into());
    }
    let mut previous = 0;
    for tag in lead_tags {
        if !validate_range(tag.first_chord, tag.last_chord) || tag.first_chord <= previous {
            return Err("invalid, overlapping or out-of-order lead tag chord range".into());
        }
        let start = motions.partition_point(|m| m.chord_index < tag.first_chord);
        let end = motions.partition_point(|m| m.chord_index <= tag.last_chord);
        if start >= end
            || motions[start..end]
                .iter()
                .zip(&fed[start..end])
                .any(|(m, active)| {
                    (!m.kind.is_cut_pass() && !matches!(m.kind, MoveKind::Lead | MoveKind::Link))
                        || active.is_none()
                        || !m.is_planar_at(level.depth)
                })
        {
            return Err("lead tag must cover only in-plane cut, lead or fed link chords".into());
        }
        previous = tag.last_chord;
    }
    let mut details = Details {
        exceptions: exceptions.to_vec(),
        ..Details::default()
    };
    let passes = collect_passes(level, motions, fed, tags, spike, &mut details);
    measure_regions(level, motions, fed, &passes, exceptions, &mut details);
    measure_smoothness(motions, fed, exceptions, &mut details);
    measure_leads(level, motions, fed, lead_tags, exceptions, &mut details);
    details.cut_crossings = leads::loaded_cut_crossings(loaded_chords);
    let mut geometric_chords: Vec<_> = passes
        .iter()
        .enumerate()
        .flat_map(|(owner, pass)| pass.cuts.iter().map(move |&index| (owner, &motions[index])))
        .collect();
    details.geometric_cut_crossings = leads::between_pass_cut_crossings(&mut geometric_chords);
    details.family_crossings = Some(measure_family_crossings(
        level,
        motions,
        &passes,
        &details.passes,
        lead_tags,
    ));
    measure_fed(motions, fed, level.tool_radius, exceptions, &mut details);
    details.tiny_move_count = details.tiny_moves.len();
    details.short_family_pass_count = details.short_family_passes.len();
    details.fed_air_count = details.fed_air.len();
    let family_gate = details.family_crossings.as_ref().filter(|_| spike);
    let unexcepted = |events: &[Event]| events.iter().any(|event| event.exception.is_none());
    for (failed, name) in [
        (
            details
                .neighbour_p95_deg
                .is_some_and(|v| v > PARALLELISM_LIMIT_DEG),
            "neighbour parallelism",
        ),
        (
            details
                .worst_spacing_cv
                .is_some_and(|v| v > SPACING_CV_LIMIT),
            "spacing uniformity",
        ),
        (
            details.monotonicity.is_some_and(|v| v < MONOTONICITY_MIN),
            "order monotonicity",
        ),
        (
            unexcepted(&details.early_region_switches),
            "early region switches",
        ),
        (spike && details.untagged_passes > 0, "untagged passes"),
        (unexcepted(&details.non_tangent_leads), "non-tangent leads"),
        (
            unexcepted(&details.inconsistent_leads),
            "inconsistent lead radius",
        ),
        (unexcepted(&details.heading_jumps), "cut heading jumps"),
        (
            family_gate.is_some_and(|crossings| crossings.same_family_cut_crossings > 0),
            "same-family cut crossings",
        ),
        (unexcepted(&details.tiny_moves), "tiny moves"),
        (
            unexcepted(&details.short_family_passes),
            "short family passes",
        ),
        (details.fed_air_share >= FED_AIR_LIMIT, "fed air"),
    ] {
        if failed {
            push_miss(&mut details.gate_misses, name);
        }
    }
    Ok(details)
}
