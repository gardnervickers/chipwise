//! Sequential planning against the stock left by each completed level, and
//! the cuts a trimmed stretch leaves without the material they rely on.

use std::collections::HashMap;
use std::sync::Arc;

use chipwise_geom::{Aabb2, Curve3, Point2, Point3, Seg2, plane2d::BoundsIndex};
use chipwise_stockview::{CommitOptions, StockView, ToolTable};
use chipwise_toolpath::{MoveKind, Span, Toolpath};

use super::{
    Linker, OpInput, PlanEnv, PlanError, PlanErrorKind, PlanOptions, ResolvedOperation,
    ResolvedPass, SplitReason, Stage, link_resolved, resolve::resolve_passes,
};

/// Canonical paths and the immutable stock state after their replay.
pub struct PlannedLevels {
    /// One path per level in the input order.
    pub paths: Vec<Toolpath>,
    /// Stock after the last path, or the input stock for an empty sequence.
    pub stock: Arc<dyn StockView>,
}

/// Plan and replay each level in order, passing the current stock to the next
/// planning callback. The callback can use this view in its pattern, planning
/// environment and linker. Each path replays with the supplied tool table
/// and commit options.
///
/// Stops at the first planning or replay failure, including a collision
/// recorded by a successful replay. Callers can retain their initial
/// snapshot by passing a clone of its `Arc`.
pub fn plan_levels<I>(
    levels: I,
    mut stock: Arc<dyn StockView>,
    tools: &ToolTable,
    commit: CommitOptions,
    mut plan_level: impl FnMut(I::Item, &dyn StockView) -> Result<Toolpath, PlanError>,
) -> Result<PlannedLevels, PlanError>
where
    I: IntoIterator,
{
    let mut paths = Vec::new();
    for level in levels {
        let path = plan_level(level, stock.as_ref())?;
        let next = stock.commit(&path, tools, commit).map_err(|error| {
            PlanError::new(
                &path.op,
                Stage::Validation,
                None,
                PlanErrorKind::CollisionUnresolved,
                format!("Could not replay level against in-process stock. {error}"),
            )
        })?;
        if let Some(collision) = next
            .last_commit()
            .and_then(|record| record.collisions.first())
        {
            return Err(PlanError::new(
                &path.op,
                Stage::Validation,
                Some(Point3::from_array(collision.location)),
                PlanErrorKind::CollisionUnresolved,
                format!("Stock replay found a collision in a planned level. {collision:?}"),
            ));
        }
        stock = next;
        paths.push(path);
    }
    Ok(PlannedLevels { paths, stock })
}

/// Cuts whose heights along the tool axis differ by less than this, in mm,
/// are at one level.
const LEVEL_MM: f64 = 1e-3;
/// How far a kept pose may lie from the authored chord it repeats, in mm.
const ON_CHORD_MM: f64 = 1e-6;
/// Chord error of a flattened arc or helix, in mm.
const FLATTEN_MM: f64 = 1e-3;
/// Chord parameters closer than this are equal.
const PARAMETER: f64 = 1e-12;

impl ResolvedOperation {
    /// Plan `job`, whose resolution leaves out the stretches an obstacle
    /// blocks, as a collision trim or setup fixture clipping does, and link
    /// only the cuts proved to meet no more material than authored.
    ///
    /// A pass relies on every pass above it and on the passes at its level
    /// the linker cuts before it when it links the trimmed passes, the order
    /// their engagement is planned for: a stretch left out of one leaves the
    /// material its cutter
    /// would have swept. Each pass keeps what comes before its own first
    /// stretch left out, and before its cutter first comes within a cutter
    /// diameter of a stretch left out of a pass it relies on. The rest of
    /// the pass is left out whole, whichever way it turns, so later cuts see
    /// it too. The linked path must cut every kept pass after the kept passes
    /// it relies on and overlaps. Where even the authored cut leaves a
    /// stretch out, its shape is unknown: its pass keeps what comes before
    /// it, and no pass that might rely on it is cut. Refuses, located, when
    /// the tool axis varies, a pass changes level while cutting, the authored
    /// cuts cannot account for every kept cut or the linker orders a kept
    /// pass too soon.
    pub fn carried(
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
        linker: &dyn Linker,
        options: &PlanOptions,
    ) -> Result<(Toolpath, Self), PlanError> {
        let trimmed = resolve_passes(job, env, options, false, None)?;
        // Fixture clipping leaves stretches out too; the authored cuts keep
        // it. What even they leave out is unknown, and trimmed.
        let authoring = PlanOptions {
            trim_setup_fixtures: false,
            ..*options
        };
        let authoring_job = OpInput {
            collision_response: super::CollisionResponse::Trim,
            ..job.clone()
        };
        let authored = resolve_passes(&authoring_job, env, &authoring, true, None)?;
        // The order the linker cuts the trimmed passes in is the one their
        // engagement at a level is planned for.
        let reference = link_resolved(job, env, linker, &trimmed)?;
        let rank: HashMap<u32, usize> = cuts_by_pass(&reference)
            .into_iter()
            .map(|(pass, (first, _, _))| (pass, first))
            .collect();
        let radius = env.assembly.cutter().profile().max_radius();
        let refuse = |at, why: &str| {
            PlanError::new(
                &job.op,
                Stage::Clearance,
                at,
                PlanErrorKind::CollisionUnresolved,
                why,
            )
        };
        let check = || env.cancellation.check(&job.op, Stage::Clearance);
        let carry =
            carry(&authored.passes, &trimmed.passes, &rank, radius, &check).map_err(|stop| {
                match stop {
                    Stop::Unknown { at, why } => refuse(at, why),
                    Stop::Cancelled(error) => *error,
                }
            })?;
        let resolved = Self {
            passes: carry.passes,
            ..trimmed
        };
        let path = link_resolved(job, env, linker, &resolved)?;
        if let Some(late) = cut_too_soon(&path, &carry.relies) {
            return Err(refuse(
                late,
                "The linker cuts a pass before a pass it relies on.",
            ));
        }
        Ok((path, resolved))
    }
}

/// Why no carried pieces were made.
#[derive(Debug)]
enum Stop {
    /// What a kept cut relies on cannot be told, near `at`.
    Unknown {
        at: Option<Point3>,
        why: &'static str,
    },
    Cancelled(Box<PlanError>),
}

/// The kept pieces, and each pair of kept passes `(earlier, later)` where
/// the later relies on the earlier and their cutters overlap.
#[derive(Debug)]
struct Carry {
    passes: Vec<ResolvedPass>,
    relies: Vec<(u32, u32)>,
}

/// One authored chord between consecutive poses of a pass.
struct Chord {
    from: Point3,
    to: Point3,
    /// The arc or helix, when the chord is not straight. It is kept or
    /// left out whole.
    curve: Option<Curve3>,
    /// The chord across the tool axis, flattened for a curve.
    plane: Vec<Point2>,
    /// Path length along the pass to the chord's start, and its own length.
    s: f64,
    length: f64,
    kind: MoveKind,
    /// Parameter intervals of the chord that trimmed pieces keep.
    kept: Vec<[f64; 2]>,
}

/// An authored pass in path order.
struct Pass {
    id: u32,
    order: usize,
    chords: Vec<Chord>,
    /// Path length from which even the authored cut leaves a stretch out,
    /// so its shape is unknown.
    unknown: f64,
}

/// Planar segments of passes already decided, with a broad phase.
struct Footprint {
    pass: u32,
    segments: Vec<[Point2; 2]>,
    index: BoundsIndex,
    bounds: Aabb2,
}

impl Footprint {
    fn new(pass: u32, segments: Vec<[Point2; 2]>) -> Self {
        let index = BoundsIndex::new(segments.iter().map(Aabb2::from_points));
        let bounds = Aabb2::from_points(segments.iter().flatten());
        Self {
            pass,
            segments,
            index,
            bounds,
        }
    }

    /// The parameters along `line` closer than `reach` to any segment, as
    /// the hull of their intervals.
    fn near(&self, line: [Point2; 2], reach: f64) -> Option<[f64; 2]> {
        let query = Aabb2::from_points(line).expanded(reach);
        if self.segments.is_empty() || !self.bounds.intersects(&query) {
            return None;
        }
        let mut hull: Option<[f64; 2]> = None;
        self.index.visit_overlaps(query, |i| {
            if let Some([lo, hi]) = near_interval(line, self.segments[i], reach) {
                hull = Some(hull.map_or([lo, hi], |[a, b]| [a.min(lo), b.max(hi)]));
            }
            true
        });
        hull
    }
}

/// The pieces of `trimmed` proved to rely on nothing `authored` has and
/// `trimmed` lacks, for a cutter of `radius`, and the order they need.
/// At a level, a pass relies on the passes `rank` puts before it; one it
/// does not rank, left out whole, comes first.
fn carry(
    authored: &[ResolvedPass],
    trimmed: &[ResolvedPass],
    rank: &HashMap<u32, usize>,
    radius: f64,
    check: &dyn Fn() -> Result<(), PlanError>,
) -> Result<Carry, Stop> {
    let mut samples = authored
        .iter()
        .chain(trimmed)
        .flat_map(|piece| &piece.samples);
    let Some(axis) = samples.next().map(|sample| sample.axis.get()) else {
        return Ok(Carry {
            passes: Vec::new(),
            relies: Vec::new(),
        });
    };
    if let Some(sample) = samples.find(|sample| sample.axis.get().distance(axis) > 1e-9) {
        return Err(Stop::Unknown {
            at: Some(sample.tip),
            why: "The tool axis varies, so the cuts have no common levels to carry a trimmed stretch through.",
        });
    }
    let (u, v) = axis.any_orthonormal_pair();
    let across = |point: Point3| Point2::new(point.dot(u), point.dot(v));
    let height = |point: Point3| point.dot(axis);

    let mut passes: Vec<Pass> = Vec::new();
    let mut by_id = HashMap::<u32, usize>::new();
    for piece in authored {
        let Some(first) = piece.samples.first() else {
            continue;
        };
        let index = *by_id.entry(piece.info.id).or_insert_with(|| {
            passes.push(Pass {
                id: piece.info.id,
                order: passes.len(),
                chords: Vec::new(),
                unknown: f64::INFINITY,
            });
            passes.len() - 1
        });
        let pass = &mut passes[index];
        let ended = pass
            .chords
            .last()
            .map_or(0.0, |chord: &Chord| chord.s + chord.length);
        if piece.split_before.is_some_and(SplitReason::at_obstacle) {
            pass.unknown = pass.unknown.min(ended);
        }
        let chords = &mut pass.chords;
        let mut s = chords
            .last()
            .map_or(0.0, |chord: &Chord| ended + chord.to.distance(first.tip));
        for (i, pair) in piece.samples.windows(2).enumerate() {
            let curve = piece
                .curves
                .get(i)
                .copied()
                .filter(|curve| !matches!(curve, Curve3::Line { .. }));
            let points = curve.map_or_else(
                || vec![pair[0].tip, pair[1].tip],
                |curve| curve.flatten(FLATTEN_MM),
            );
            if points.len() < 2 {
                return Err(Stop::Unknown {
                    at: Some(pair[0].tip),
                    why: "An authored arc could not be flattened.",
                });
            }
            let length = curve.map_or_else(|| pair[0].tip.distance(pair[1].tip), |c| c.length());
            chords.push(Chord {
                from: pair[0].tip,
                to: pair[1].tip,
                curve,
                plane: points.into_iter().map(across).collect(),
                s,
                length,
                kind: pair[1].kind,
                kept: Vec::new(),
            });
            s += length;
        }
        if piece.split_after.is_some_and(SplitReason::at_obstacle) {
            pass.unknown = pass.unknown.min(s);
        }
    }

    // Each trimmed chord as a stretch of one authored chord of its pass.
    let mut cursors = HashMap::<u32, usize>::new();
    let mut stretches = Vec::with_capacity(trimmed.len());
    for piece in trimmed {
        let Some(&pass) = by_id.get(&piece.info.id) else {
            return Err(Stop::Unknown {
                at: piece.samples.first().map(|sample| sample.tip),
                why: "A kept cut is not part of the authored cut, so what it relies on is unknown.",
            });
        };
        let chords = &mut passes[pass].chords;
        let cursor = cursors.entry(piece.info.id).or_insert(0);
        let mut mapped = Vec::with_capacity(piece.samples.len().saturating_sub(1));
        for (k, pair) in piece.samples.windows(2).enumerate() {
            let curve = piece
                .curves
                .get(k)
                .copied()
                .filter(|curve| !matches!(curve, Curve3::Line { .. }));
            let found = (*cursor..chords.len()).find_map(|j| {
                let chord = &chords[j];
                let span = match (curve, chord.curve) {
                    (None, None) => {
                        let start = on_line(chord.from, chord.to, pair[0].tip)?;
                        let end = on_line(chord.from, chord.to, pair[1].tip)?;
                        (end + PARAMETER >= start).then_some([start, end.max(start)])
                    }
                    (Some(a), Some(b)) if a == b => Some([0.0, 1.0]),
                    _ => None,
                }?;
                Some((j, span))
            });
            let Some((j, span)) = found else {
                return Err(Stop::Unknown {
                    at: Some(pair[0].tip),
                    why: "A kept cut is not part of the authored cut, so what it relies on is unknown.",
                });
            };
            *cursor = j;
            chords[j].kept.push(span);
            mapped.push((j, span));
        }
        stretches.push((pass, mapped));
    }

    // Each pass's level is the height of its cuts; entries may come down to it.
    let mut levels = Vec::with_capacity(passes.len());
    for pass in &mut passes {
        let mut cuts = pass
            .chords
            .iter()
            .filter(|chord| chord.kind == MoveKind::Cut)
            .flat_map(|chord| [chord.from, chord.to])
            .map(height);
        let level = cuts.next().unwrap_or(f64::NEG_INFINITY);
        if let Some(chord) = pass
            .chords
            .iter()
            .filter(|chord| chord.kind == MoveKind::Cut)
            .find(|chord| {
                [chord.from, chord.to]
                    .map(height)
                    .iter()
                    .any(|h| (h - level).abs() > LEVEL_MM)
            })
        {
            return Err(Stop::Unknown {
                at: Some(chord.from),
                why: "A pass changes level while it cuts, so the cuts relying on it are unknown.",
            });
        }
        for chord in &mut pass.chords {
            chord.kept = merged(std::mem::take(&mut chord.kept));
        }
        levels.push(level);
    }
    // Passes above come first, then each level in the order it is cut, so
    // every pass is decided after all the passes it relies on.
    let mut sequence: Vec<usize> = (0..passes.len()).collect();
    sequence.sort_by_key(|&i| {
        let ranked = rank.get(&passes[i].id).map_or(0, |rank| rank + 1);
        (
            -(levels[i] / LEVEL_MM).round() as i64,
            ranked,
            passes[i].order,
        )
    });

    // Two cutters overlap when their centres are closer than this.
    let reach = 2.0 * radius + 2.0 * FLATTEN_MM;
    let mut kept_until = vec![0.0; passes.len()];
    let mut withheld: Vec<Footprint> = Vec::new();
    let mut kept: Vec<Footprint> = Vec::new();
    let mut relies = Vec::new();
    // After a stretch of unknown shape, nothing that might rely on it is cut.
    let mut unknown = false;
    for &index in &sequence {
        check().map_err(|error| Stop::Cancelled(Box::new(error)))?;
        let pass = &passes[index];
        let mut until = if unknown { 0.0 } else { pass.unknown };
        unknown |= pass.unknown.is_finite();
        for chord in pass.chords.iter().filter(|chord| chord.kind.is_cutting()) {
            if chord.s >= until {
                break;
            }
            // Its own first stretch left out. A chord that does not move
            // leaves nothing.
            let missing = match chord.kept.first() {
                _ if chord.length <= 0.0 => None,
                Some(&[a, _]) if a > PARAMETER => Some(0.0),
                Some(&[_, b]) if b < 1.0 - PARAMETER || chord.kept.len() > 1 => Some(b),
                Some(_) => None,
                None => Some(0.0),
            };
            // Its cutter first meeting what a pass it relies on leaves.
            let lines = chord.plane.windows(2).map(|pair| [pair[0], pair[1]]);
            let reached = if chord.curve.is_some() {
                lines
                    .clone()
                    .any(|line| {
                        withheld
                            .iter()
                            .any(|f| f.near(line, reach + FLATTEN_MM).is_some())
                    })
                    .then_some(0.0)
            } else {
                withheld
                    .iter()
                    .filter_map(|f| f.near([chord.plane[0], chord.plane[1]], reach))
                    .map(|[lo, _]| lo)
                    .reduce(f64::min)
            };
            if let Some(t) = [missing, reached].into_iter().flatten().reduce(f64::min) {
                let at = chord.s
                    + if chord.curve.is_some() {
                        0.0
                    } else {
                        t * chord.length
                    };
                until = until.min(at);
                break;
            }
        }
        kept_until[index] = until;
        let [mut before, mut after] = [Vec::new(), Vec::new()];
        for chord in pass.chords.iter().filter(|chord| chord.kind.is_cutting()) {
            let split = if chord.length > 0.0 {
                ((until - chord.s) / chord.length).clamp(0.0, 1.0)
            } else if chord.s < until {
                1.0
            } else {
                0.0
            };
            for pair in chord.plane.windows(2) {
                let [a, b] = [pair[0], pair[1]];
                if split >= 1.0 {
                    before.push([a, b]);
                } else if split <= 0.0 || chord.curve.is_some() {
                    after.push([a, b]);
                } else {
                    let middle = a.lerp(b, split);
                    before.push([a, middle]);
                    after.push([middle, b]);
                }
            }
        }
        let own = Footprint::new(pass.id, before);
        for earlier in &kept {
            let overlaps = own
                .segments
                .iter()
                .any(|&segment| earlier.near(segment, reach + FLATTEN_MM).is_some());
            if overlaps {
                relies.push((earlier.pass, pass.id));
            }
        }
        kept.push(own);
        withheld.push(Footprint::new(pass.id, after));
    }

    let mut kept_pieces = Vec::with_capacity(trimmed.len());
    for (piece, (pass, mapped)) in trimmed.iter().zip(&stretches) {
        let chords = &passes[*pass].chords;
        let until = kept_until[*pass];
        // The chords of the piece kept, and how far along the last one.
        let mut end = None;
        for (k, &(index, [t0, t1])) in mapped.iter().enumerate() {
            let chord = &chords[index];
            let at = if chord.curve.is_some() {
                if chord.s + chord.length <= until {
                    1.0
                } else {
                    0.0
                }
            } else if chord.length > 0.0 {
                let t = (until - chord.s) / chord.length;
                if t1 <= t + PARAMETER {
                    1.0
                } else if t0 >= t {
                    0.0
                } else {
                    (t - t0) / (t1 - t0)
                }
            } else if chord.s < until {
                1.0
            } else {
                0.0
            };
            if at <= PARAMETER {
                break;
            }
            end = Some((k, at));
            if at < 1.0 - PARAMETER {
                break;
            }
        }
        if let Some((last, at)) = end {
            kept_pieces.extend(prefix(piece, last, at));
        }
    }
    Ok(Carry {
        passes: kept_pieces,
        relies,
    })
}

/// The part of `piece` up to parameter `at` of its chord `last`, or `None`
/// when it does not cut. A new end lies on a straight chord.
fn prefix(piece: &ResolvedPass, last: usize, at: f64) -> Option<ResolvedPass> {
    let mut kept = piece.slice(0..last + 2);
    if at < 1.0 - PARAMETER {
        let [from, to] = [&piece.samples[last], &piece.samples[last + 1]];
        let end = kept.samples.last_mut()?;
        end.tip = from.tip.lerp(to.tip, at);
        end.contact = None;
        let tip = end.tip;
        if let (Some(values), Some(original)) =
            (&mut kept.guide_parameters, &piece.guide_parameters)
        {
            values[last + 1] = original[last] + (original[last + 1] - original[last]) * at;
        }
        if let Some(lift) = kept.off_contact.last_mut() {
            *lift = None;
        }
        if let Some(curve) = kept.curves.last_mut() {
            *curve = Curve3::Line {
                from: from.tip,
                to: tip,
            };
        }
        kept.split_after = Some(SplitReason::PoseCollision);
    }
    let cuts = kept
        .samples
        .iter()
        .skip(1)
        .any(|sample| sample.kind.is_cutting());
    let moves = kept
        .samples
        .windows(2)
        .any(|pair| pair[0].tip != pair[1].tip);
    (cuts && moves).then_some(kept)
}

/// Where the path first cuts a pass before one it relies on, if it does or
/// a pass that must be ordered is not cut.
fn cut_too_soon(path: &Toolpath, relies: &[(u32, u32)]) -> Option<Option<Point3>> {
    let cuts = cuts_by_pass(path);
    relies.iter().find_map(
        |(earlier, later)| match (cuts.get(earlier), cuts.get(later)) {
            (Some(&(_, last, _)), Some(&(first, _, at))) if last > first => Some(Some(at)),
            (Some(_), Some(_)) => None,
            _ => Some(None),
        },
    )
}

/// For each pass the path cuts, the positions of its first and last cuts
/// among all cuts, and where its first cut starts.
fn cuts_by_pass(path: &Toolpath) -> HashMap<u32, (usize, usize, Point3)> {
    let mut cuts = HashMap::<u32, (usize, usize, Point3)>::new();
    let mut count = 0;
    let mut note = |pass: Option<u32>, at: Point3| {
        count += 1;
        if let Some(pass) = pass {
            let entry = cuts.entry(pass).or_insert((count, count, at));
            entry.1 = count;
        }
    };
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for motion in moves.iter().filter(|motion| motion.kind.is_cutting()) {
                    note(motion.tag.pass, motion.curve.start());
                }
            }
            Span::Spline {
                kind, tag, curve, ..
            } if kind.is_cutting() => note(tag.pass, curve.start()),
            Span::Simultaneous { samples, .. } => {
                for sample in samples.iter().skip(1).filter(|s| s.kind.is_cutting()) {
                    note(sample.tag.pass, sample.tip);
                }
            }
            _ => (),
        }
    }
    cuts
}

/// Where `point` lies along the straight chord, if it lies on it.
fn on_line(from: Point3, to: Point3, point: Point3) -> Option<f64> {
    let direction = to - from;
    let squared = direction.length_squared();
    let t = if squared > 0.0 {
        ((point - from).dot(direction) / squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (from.lerp(to, t).distance(point) <= ON_CHORD_MM).then_some(t)
}

/// Sorted, disjoint intervals covering the same parameters.
fn merged(mut intervals: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(intervals.len());
    for [lo, hi] in intervals {
        match out.last_mut() {
            Some(last) if lo <= last[1] + PARAMETER => last[1] = last[1].max(hi),
            _ => out.push([lo, hi]),
        }
    }
    out
}

/// The parameters along `line` closer than `reach` to `segment`. The
/// distance is convex along the line, so they form one interval. Its ends
/// are rounded outwards.
fn near_interval(line: [Point2; 2], [from, to]: [Point2; 2], reach: f64) -> Option<[f64; 2]> {
    let segment = Seg2::Line { from, to };
    let gap = |t: f64| {
        let point = line[0].lerp(line[1], t);
        segment.closest_point(point).distance(point) - reach
    };
    let (mut a, mut b) = (0.0, 1.0);
    for _ in 0..100 {
        let (m1, m2) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
        if gap(m1) < gap(m2) {
            b = m2;
        } else {
            a = m1;
        }
    }
    let best = 0.5 * (a + b);
    if gap(best) >= 0.0 {
        return None;
    }
    let edge = |mut inside: f64, mut outside: f64| {
        for _ in 0..100 {
            let mid = 0.5 * (inside + outside);
            if gap(mid) < 0.0 {
                inside = mid;
            } else {
                outside = mid;
            }
        }
        outside
    };
    let lo = if gap(0.0) < 0.0 { 0.0 } else { edge(best, 0.0) };
    let hi = if gap(1.0) < 0.0 { 1.0 } else { edge(best, 1.0) };
    Some([lo, hi])
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use chipwise_geom::{Curve3, Point3, Unit3};
    use chipwise_toolpath::{
        Feed, Move, MoveKind, MoveTag, OpId, PoseSample, Span, ToolId, Toolpath,
    };

    use super::{Carry, PlanError, PlanErrorKind, ResolvedPass, SplitReason, Stage, Stop};
    use crate::pattern::PassInfo;

    fn carry(authored: &[ResolvedPass], trimmed: &[ResolvedPass]) -> Result<Carry, Stop> {
        super::carry(authored, trimmed, &HashMap::new(), RADIUS, &|| Ok(()))
    }

    const RADIUS: f64 = 1.0;
    /// Centre distance within which two cutters of [RADIUS] overlap, with
    /// the chord error allowance.
    const REACH: f64 = 2.0 * RADIUS + 2.0 * super::FLATTEN_MM;
    const XS: [f64; 6] = [0.0, 4.0, 8.0, 12.0, 16.0, 20.0];

    /// How far before a stretch left out along x a cutter `offset` across
    /// from its line starts to overlap a cutter on it.
    fn spread(offset: f64) -> f64 {
        (REACH * REACH - offset * offset).sqrt()
    }

    fn piece(id: u32, tips: &[[f64; 3]]) -> ResolvedPass {
        ResolvedPass {
            info: PassInfo::cut(id, tips[0][2]),
            samples: tips
                .iter()
                .map(|&[x, y, z]| PoseSample {
                    tip: Point3::new(x, y, z),
                    axis: Unit3::Z,
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(100.0),
                    contact: None,
                    tag: MoveTag::default(),
                })
                .collect(),
            curves: Vec::new(),
            guide_parameters: None,
            axis_decisions: Vec::new(),
            off_contact: Vec::new(),
            split_before: None,
            split_after: None,
        }
    }

    /// A row along x at `y` and height `z`, sampled at `xs`.
    fn row(id: u32, xs: &[f64], y: f64, z: f64) -> ResolvedPass {
        piece(id, &xs.iter().map(|&x| [x, y, z]).collect::<Vec<_>>())
    }

    /// The row with x in (8, 12) left out, as a collision leaves it.
    fn trimmed_row(id: u32, y: f64, z: f64) -> [ResolvedPass; 2] {
        let mut left = row(id, &XS[..3], y, z);
        left.split_after = Some(SplitReason::PoseCollision);
        let mut right = row(id, &XS[3..], y, z);
        right.split_before = Some(SplitReason::PoseCollision);
        [left, right]
    }

    /// The x extent of each kept piece of `id`.
    fn extents(carry: &Carry, id: u32) -> Vec<[f64; 2]> {
        carry
            .passes
            .iter()
            .filter(|pass| pass.info.id == id)
            .map(|pass| {
                let xs = pass.samples.iter().map(|sample| sample.tip.x);
                [
                    xs.clone().fold(f64::INFINITY, f64::min),
                    xs.fold(f64::NEG_INFINITY, f64::max),
                ]
            })
            .collect()
    }

    fn assert_extents(carry: &Carry, id: u32, expected: &[[f64; 2]]) {
        let found = extents(carry, id);
        assert_eq!(found.len(), expected.len(), "pass {id}: {found:?}");
        for (found, expected) in found.iter().zip(expected) {
            assert!(
                (found[0] - expected[0]).abs() < 1e-9 && (found[1] - expected[1]).abs() < 1e-9,
                "pass {id}: {found:?} != {expected:?}"
            );
        }
    }

    #[test]
    fn a_pass_keeps_only_what_comes_before_its_gap_and_the_levels_below_follow() {
        let authored = [
            row(0, &XS, 0.0, 2.0),
            row(1, &XS, 0.0, 1.0),
            row(2, &XS, 0.0, 0.0),
        ];
        let [left, right] = trimmed_row(1, 0.0, 1.0);
        let trimmed = [authored[0].clone(), left, right, authored[2].clone()];

        let carried = carry(&authored, &trimmed).unwrap();

        // The level above is untouched. The trimmed row keeps what comes
        // before its gap; what follows it is left out whole. The row below
        // stops a cutter diameter before the first of that.
        assert_extents(&carried, 0, &[[0.0, 20.0]]);
        assert_extents(&carried, 1, &[[0.0, 8.0]]);
        assert_extents(&carried, 2, &[[0.0, 8.0 - REACH]]);
        let ends: Vec<_> = carried.passes.iter().map(|pass| pass.split_after).collect();
        assert_eq!(
            ends,
            [
                None,
                Some(SplitReason::PoseCollision),
                Some(SplitReason::PoseCollision)
            ]
        );
        assert_eq!(carried.relies, [(0, 1), (0, 2), (1, 2)]);
    }

    #[test]
    fn what_a_pass_leaves_carries_on_down_and_stops_past_a_cutter() {
        // Each level steps sideways, as down a sloping wall. Level 2 is out
        // of reach of level 0, so only what level 1 leaves reaches it; level
        // 3 is just out of reach of level 2.
        let step = 1.5;
        let authored = [
            row(0, &XS, 0.0, 3.0),
            row(1, &XS, step, 2.0),
            row(2, &XS, 2.0 * step, 1.0),
            row(3, &XS, 2.0 * step + REACH + 0.01, 0.0),
        ];
        let [left, right] = trimmed_row(0, 0.0, 3.0);
        let trimmed = [
            left,
            right,
            authored[1].clone(),
            authored[2].clone(),
            authored[3].clone(),
        ];

        let carried = carry(&authored, &trimmed).unwrap();

        let spread = spread(step);
        assert_extents(&carried, 0, &[[0.0, 8.0]]);
        assert_extents(&carried, 1, &[[0.0, 8.0 - spread]]);
        assert_extents(&carried, 2, &[[0.0, 8.0 - 2.0 * spread]]);
        assert_extents(&carried, 3, &[[0.0, 20.0]]);
    }

    #[test]
    fn a_pass_that_returns_past_its_own_gap_and_later_passes_beside_it_are_left_out() {
        let step = 1.5;
        // Pass 5 runs out along y = 10 and back along y = 11.5, passing its
        // own gap on the way back.
        let outward: Vec<_> = XS.iter().map(|&x| [x, 10.0, 0.0]).collect();
        let back: Vec<_> = XS.iter().rev().map(|&x| [x, 10.0 + step, 0.0]).collect();
        let authored = [
            row(0, &XS, -step, 0.0),
            row(1, &XS, 0.0, 0.0),
            row(2, &XS, step, 0.0),
            piece(5, &[outward.clone(), back.clone()].concat()),
        ];
        let [left, right] = trimmed_row(1, 0.0, 0.0);
        let mut out = piece(5, &outward[..3]);
        out.split_after = Some(SplitReason::PoseCollision);
        let mut rest = piece(5, &[&outward[3..], &back[..]].concat());
        rest.split_before = Some(SplitReason::PoseCollision);
        let trimmed = [
            authored[0].clone(),
            left,
            right,
            authored[2].clone(),
            out,
            rest,
        ];

        let carried = carry(&authored, &trimmed).unwrap();

        // The pass cut before the trimmed one keeps its cut; the one after
        // stops where its cutter comes within reach of what is left.
        assert_extents(&carried, 0, &[[0.0, 20.0]]);
        assert_extents(&carried, 1, &[[0.0, 8.0]]);
        assert_extents(&carried, 2, &[[0.0, 8.0 - spread(step)]]);
        // The return is never cut: it would cut beside the gap.
        assert_extents(&carried, 5, &[[0.0, 8.0]]);
        assert!(
            carried
                .passes
                .iter()
                .flat_map(|pass| &pass.samples)
                .all(|sample| sample.tip.y != 10.0 + step)
        );
    }

    #[test]
    fn at_a_level_the_order_passes_are_cut_in_decides_which_relies_on_which() {
        // Pass 2 comes later in the pattern but is cut first, so it relies
        // on nothing pass 1 leaves and pass 1 relies on it.
        let authored = [row(1, &XS, 0.0, 0.0), row(2, &XS, 1.5, 0.0)];
        let [left, right] = trimmed_row(1, 0.0, 0.0);
        let trimmed = [left, right, authored[1].clone()];
        let rank = HashMap::from([(2, 0), (1, 5)]);

        let carried = super::carry(&authored, &trimmed, &rank, RADIUS, &|| Ok(())).unwrap();

        assert_extents(&carried, 1, &[[0.0, 8.0]]);
        assert_extents(&carried, 2, &[[0.0, 20.0]]);
        assert_eq!(carried.relies, [(2, 1)]);
    }

    #[test]
    fn a_pass_trimmed_from_its_start_is_left_out_whole() {
        let step = 1.5;
        let mut kept = row(0, &XS[3..], 0.0, 1.0);
        kept.split_before = Some(SplitReason::PoseCollision);
        let below = row(1, &[-8.0, -4.0, 0.0, 4.0, 8.0, 12.0, 16.0, 20.0], step, 0.0);
        let authored = [row(0, &XS, 0.0, 1.0), below.clone()];

        let carried = carry(&authored, &[kept, below]).unwrap();

        assert_extents(&carried, 0, &[]);
        assert_extents(&carried, 1, &[[-8.0, -spread(step)]]);
        assert!(carried.relies.is_empty());
    }

    #[test]
    fn a_stretch_of_unknown_shape_holds_every_pass_that_might_rely_on_it() {
        // Even the authored cut of level 1 leaves x in (8, 12) out, so what
        // it would sweep there is unknown. Level 2 above is decided first.
        let [left, right] = trimmed_row(1, 0.0, 1.0);
        let mut left = left;
        left.split_after = Some(SplitReason::SweepCollision);
        let authored = [row(2, &XS, 50.0, 2.0), left, right, row(0, &XS, 100.0, 0.0)];

        let carried = carry(&authored, &authored).unwrap();

        assert_extents(&carried, 2, &[[0.0, 20.0]]);
        assert_extents(&carried, 1, &[[0.0, 8.0]]);
        // Far from it, but below: nothing proves it clear.
        assert_extents(&carried, 0, &[]);
    }

    #[test]
    fn nothing_trimmed_keeps_every_piece_unchanged() {
        let authored = [row(0, &XS, 0.0, 1.0), row(1, &XS, 0.0, 0.0)];
        let carried = carry(&authored, &authored).unwrap();
        assert_eq!(carried.passes, authored);
        assert_eq!(carried.relies, [(0, 1)]);
    }

    #[test]
    fn cuts_whose_reliance_is_unknown_are_refused() {
        let authored = [row(0, &XS, 0.0, 1.0), row(1, &XS, 0.0, 0.0)];
        let unknown = |result: Result<Carry, Stop>| match result {
            Err(Stop::Unknown { at, .. }) => at,
            other => panic!("{other:?}"),
        };
        // A kept cut off the authored chords.
        let moved = [row(0, &XS, 0.5, 1.0), authored[1].clone()];
        assert_eq!(
            unknown(carry(&authored, &moved)),
            Some(Point3::new(0.0, 0.5, 1.0))
        );
        // No common levels.
        let mut tilted = authored.clone();
        tilted[1].samples[2].axis = Unit3::X;
        unknown(carry(&tilted, &tilted));
        // A cut that changes level.
        let ramp = [piece(
            0,
            &[[0.0, 0.0, 1.0], [4.0, 0.0, 1.0], [8.0, 0.0, 0.0]],
        )];
        assert_eq!(
            unknown(carry(&ramp, &ramp)),
            Some(Point3::new(4.0, 0.0, 1.0))
        );
    }

    #[test]
    fn a_cancelled_carry_stops_with_the_cancellation() {
        let authored = [row(0, &XS, 0.0, 1.0), row(1, &XS, 0.0, 0.0)];
        let cancelled = || {
            Err(PlanError::new(
                &OpId("op".into()),
                Stage::Clearance,
                None,
                PlanErrorKind::Cancelled,
                "Cancelled.",
            ))
        };
        let stop =
            super::carry(&authored, &authored, &HashMap::new(), RADIUS, &cancelled).unwrap_err();
        assert!(
            matches!(&stop, Stop::Cancelled(error) if error.kind == PlanErrorKind::Cancelled),
            "{stop:?}"
        );
    }

    #[test]
    fn a_path_that_cuts_a_pass_before_one_it_relies_on_is_refused() {
        let cut = |pass: u32, x: f64| Move {
            curve: Curve3::Line {
                from: Point3::new(x, 0.0, 0.0),
                to: Point3::new(x + 1.0, 0.0, 0.0),
            },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            tag: MoveTag {
                pass: Some(pass),
                ..MoveTag::default()
            },
        };
        let path = |moves: Vec<Move>| Toolpath {
            op: OpId("op".into()),
            tool: ToolId("t".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
            tolerance: Default::default(),
        };
        let relies = [(0, 1)];
        let ordered = path(vec![cut(0, 0.0), cut(0, 1.0), cut(1, 2.0)]);
        assert_eq!(super::cut_too_soon(&ordered, &relies), None);
        let early = path(vec![cut(0, 0.0), cut(1, 2.0), cut(0, 1.0)]);
        assert_eq!(
            super::cut_too_soon(&early, &relies),
            Some(Some(Point3::new(2.0, 0.0, 0.0)))
        );
        let missing = path(vec![cut(0, 0.0)]);
        assert_eq!(super::cut_too_soon(&missing, &relies), Some(None));
    }
}
