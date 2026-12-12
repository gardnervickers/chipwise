//! Sequential planning against the stock left by each completed level, and
//! the cuts a trimmed stretch leaves without the material they rely on.

use std::collections::HashMap;
use std::sync::Arc;

use chipwise_geom::{Aabb2, Curve3, Point2, Point3, Seg2, plane2d::BoundsIndex};
use chipwise_stockview::{CommitOptions, StockView, ToolTable};
use chipwise_toolpath::{PoseSample, Toolpath};

use super::{
    OpInput, PlanEnv, PlanError, PlanErrorKind, PlanOptions, ResolvedOperation, ResolvedPass,
    SplitReason, Stage, resolve::resolve_passes,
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
/// Carried stretches checked per authored chord before the carry is
/// refused as unbounded.
const WORK_PER_CHORD: usize = 64;

impl ResolvedOperation {
    /// Resolve `job`, which must trim the stretches a collision blocks, and
    /// leave out every cut that relies on a trimmed stretch.
    ///
    /// A trimmed stretch leaves the material it was to remove. A cut below
    /// it, or a later cut at its level, whose cutter reaches that material
    /// would take more than its own depth or width, so it is left out too,
    /// and its own material carries on in turn. Each kept cut then meets no
    /// more material than it was planned against. Cuts are compared with
    /// the authored cuts a preview keeps. Refuses, located, when the tool
    /// axis varies, the authored cuts cannot account for every kept cut or
    /// the carry does not settle within a bounded amount of work.
    pub fn carried(
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        options: &PlanOptions,
    ) -> Result<Self, PlanError> {
        let trimmed = resolve_passes(job, env, options, false, None)?;
        // Fixture clipping is a trim too, so the authored cuts keep it.
        let authoring = PlanOptions {
            trim_setup_fixtures: false,
            ..*options
        };
        let authored = resolve_passes(job, env, &authoring, true, None)?;
        let radius = env.assembly.cutter().profile().max_radius();
        let check = || env.cancellation.check(&job.op, Stage::Clearance);
        let passes =
            carry(&authored.passes, &trimmed.passes, radius, &check).map_err(
                |stop| match stop {
                    Stop::Unknown { at, why } => PlanError::new(
                        &job.op,
                        Stage::Clearance,
                        at,
                        PlanErrorKind::CollisionUnresolved,
                        why,
                    ),
                    Stop::Cancelled(error) => error,
                },
            )?;
        Ok(Self { passes, ..trimmed })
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
    Cancelled(PlanError),
}

/// One authored chord between consecutive poses of a piece.
struct Chord {
    pass: u32,
    /// Pattern position of the chord's pass.
    order: usize,
    from: Point3,
    to: Point3,
    /// The arc or helix, when the chord is not straight. It is kept or
    /// left out whole.
    curve: Option<Curve3>,
    /// The chord across the tool axis, flattened for a curve.
    plane: Vec<Point2>,
    /// Least and greatest height along the tool axis.
    heights: [f64; 2],
    /// Path length along the pass to the chord's start, and its own length.
    s: f64,
    length: f64,
    cutting: bool,
    /// Parameter intervals of the chord that trimmed pieces keep.
    kept: Vec<[f64; 2]>,
    /// Whether the chord continues one before it in its piece.
    joined: bool,
}

impl Chord {
    /// The path length from parameter `t` of chord `index` to where a kept
    /// cut of the pass resumes after it, if it does within `limit`.
    fn resumes(chords: &[Self], mut index: usize, mut t: f64, limit: f64) -> Option<f64> {
        let mut gone = 0.0;
        loop {
            let chord = &chords[index];
            let start = chord
                .kept
                .iter()
                .map(|&[a, _]| a)
                .filter(|&a| a >= t - PARAMETER)
                .min_by(f64::total_cmp);
            if let Some(at) = start {
                let to = gone + (at - t).max(0.0) * chord.length;
                return (to <= limit).then_some(to);
            }
            gone += (1.0 - t) * chord.length;
            index += 1;
            if gone > limit || chords.get(index).is_none_or(|next| !next.joined) {
                return None;
            }
            t = 0.0;
        }
    }
}

/// The pieces of `trimmed` left after every cut that relies on a stretch
/// `authored` has and `trimmed` lacks is left out, for a cutter of `radius`.
fn carry(
    authored: &[ResolvedPass],
    trimmed: &[ResolvedPass],
    radius: f64,
    check: &dyn Fn() -> Result<(), PlanError>,
) -> Result<Vec<ResolvedPass>, Stop> {
    let mut samples = authored
        .iter()
        .chain(trimmed)
        .flat_map(|piece| &piece.samples);
    let Some(axis) = samples.next().map(|sample| sample.axis.get()) else {
        return Ok(trimmed.to_vec());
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

    let mut chords = Vec::new();
    let mut by_pass = HashMap::<u32, Vec<usize>>::new();
    let mut orders = HashMap::<u32, usize>::new();
    let mut ends = HashMap::<u32, (Point3, f64)>::new();
    for piece in authored {
        if [piece.split_before, piece.split_after]
            .into_iter()
            .flatten()
            .any(SplitReason::at_obstacle)
        {
            return Err(Stop::Unknown {
                at: piece.samples.first().map(|sample| sample.tip),
                why: "The authored cut leaves out a stretch an obstacle blocks, so the cuts relying on it are unknown.",
            });
        }
        let Some(first) = piece.samples.first() else {
            continue;
        };
        let next = orders.len();
        let order = *orders.entry(piece.info.id).or_insert(next);
        let mut s = ends
            .get(&piece.info.id)
            .map_or(0.0, |(tip, s)| s + tip.distance(first.tip));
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
            let heights = points
                .iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], &p| {
                    [lo.min(height(p)), hi.max(height(p))]
                });
            by_pass.entry(piece.info.id).or_default().push(chords.len());
            chords.push(Chord {
                pass: piece.info.id,
                order,
                from: pair[0].tip,
                to: pair[1].tip,
                curve,
                plane: points.into_iter().map(across).collect(),
                heights,
                s,
                length,
                cutting: pair[1].kind.is_cutting(),
                kept: Vec::new(),
                joined: i > 0,
            });
            s += length;
        }
        if let Some(last) = piece.samples.last() {
            ends.insert(piece.info.id, (last.tip, s));
        }
    }

    // Each trimmed chord as a stretch of one authored chord of its pass.
    let mut cursors = HashMap::<u32, usize>::new();
    let mut stretches = Vec::with_capacity(trimmed.len());
    for piece in trimmed {
        let list = by_pass
            .get(&piece.info.id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let cursor = cursors.entry(piece.info.id).or_insert(0);
        let mut mapped = Vec::with_capacity(piece.samples.len().saturating_sub(1));
        for (k, pair) in piece.samples.windows(2).enumerate() {
            let curve = piece
                .curves
                .get(k)
                .copied()
                .filter(|curve| !matches!(curve, Curve3::Line { .. }));
            let found = (*cursor..list.len()).find_map(|j| {
                let chord = &chords[list[j]];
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
            chords[list[j]].kept.push(span);
            mapped.push((list[j], span));
        }
        stretches.push(mapped);
    }

    // A stretch left out leaves material within a cutter radius of it; a
    // cutter centred closer than this to the stretch meets that material.
    let reach = 2.0 * radius + 2.0 * FLATTEN_MM;
    let mut work = Vec::new();
    for (index, chord) in chords.iter_mut().enumerate() {
        chord.kept = merged(std::mem::take(&mut chord.kept));
        if !chord.cutting {
            continue;
        }
        // Every stretch left out is carried, however short.
        let mut start = 0.0;
        for &[lo, hi] in chord.kept.iter().chain([[1.0, 1.0]].iter()) {
            if lo > start && chord.length > 0.0 {
                work.push((index, [start, lo]));
            }
            start = start.max(hi);
        }
    }

    let index = BoundsIndex::new(chords.iter().map(|chord| {
        if chord.cutting {
            Aabb2::from_points(&chord.plane)
        } else {
            Aabb2::empty()
        }
    }));
    let budget = WORK_PER_CHORD * chords.len();
    let mut done = 0;
    let mut candidates = Vec::new();
    while let Some((withheld, [t0, t1])) = work.pop() {
        if done == budget {
            return Err(Stop::Unknown {
                at: Some(chords[withheld].from),
                why: "The trimmed stretches carry through more cuts than can be checked.",
            });
        }
        if done % 256 == 0 {
            check().map_err(Stop::Cancelled)?;
        }
        done += 1;
        let chord = &chords[withheld];
        let (points, heights) = if chord.curve.is_some() {
            (chord.plane.clone(), chord.heights)
        } else {
            let ends = [t0, t1].map(|t| chord.from.lerp(chord.to, t));
            let [a, b] = ends.map(height);
            (ends.map(across).to_vec(), [a.min(b), a.max(b)])
        };
        let (pass, order) = (chord.pass, chord.order);
        // The pass's own cut resuming after the stretch enters afresh and
        // moves away from it; only a return of the pass relies on it. Going
        // straight on, it is out of reach exactly a reach past the resumption.
        let end_s = chord.s + t1 * chord.length;
        let resumes = Chord::resumes(&chords, withheld, t1, reach).unwrap_or(0.0);
        let resume = end_s + resumes + reach + ON_CHORD_MM;
        candidates.clear();
        let bounds = Aabb2::from_points(&points).expanded(reach + FLATTEN_MM);
        index.visit_overlaps(bounds, |candidate| {
            candidates.push(candidate);
            true
        });
        for &candidate in &candidates {
            let chord = &chords[candidate];
            if chord.kept.is_empty() || heights[1] < chord.heights[0] - LEVEL_MM {
                continue;
            }
            // Material above a cut is always in its way. At its own level,
            // only a cut that comes later relies on it.
            let after = if heights[0] > chord.heights[1] + LEVEL_MM {
                None
            } else if chord.pass == pass {
                Some(resume)
            } else if chord.order > order {
                None
            } else {
                continue;
            };
            for span in reached(chord, &points, reach, after) {
                for removed in withhold(&mut chords[candidate].kept, span) {
                    work.push((candidate, removed));
                }
            }
        }
    }

    let mut passes = Vec::with_capacity(trimmed.len());
    for (piece, mapped) in trimmed.iter().zip(&stretches) {
        // Kept parts of each trimmed chord, in that chord's own parameter.
        let parts: Vec<Vec<[f64; 2]>> = mapped
            .iter()
            .map(|&(index, [t0, t1])| {
                let kept = &chords[index].kept;
                if t1 - t0 <= PARAMETER {
                    let inside = kept.iter().any(|&[a, b]| a <= t0 && t0 <= b);
                    return if inside { vec![[0.0, 1.0]] } else { Vec::new() };
                }
                kept.iter()
                    .filter_map(|&[a, b]| {
                        let (from, to) = (a.max(t0), b.min(t1));
                        (to > from).then(|| [(from - t0) / (t1 - t0), (to - t0) / (t1 - t0)])
                    })
                    .collect()
            })
            .collect();
        if parts.iter().all(
            |part| matches!(part.as_slice(), [[a, b]] if *a <= PARAMETER && *b >= 1.0 - PARAMETER),
        ) {
            passes.push(piece.clone());
            continue;
        }
        let mut run: Vec<(usize, [f64; 2])> = Vec::new();
        for (k, part) in parts.iter().enumerate() {
            for &[a, b] in part {
                let joins = run.last().is_some_and(|&(last, [_, end])| {
                    last + 1 == k && end >= 1.0 - PARAMETER && a <= PARAMETER
                });
                if !joins {
                    passes.extend(stretch(piece, &std::mem::take(&mut run)));
                }
                run.push((k, [a, b]));
            }
        }
        passes.extend(stretch(piece, &run));
    }
    Ok(passes)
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

/// Remove `span` from the kept intervals and return what was removed.
fn withhold(kept: &mut Vec<[f64; 2]>, [lo, hi]: [f64; 2]) -> Vec<[f64; 2]> {
    let mut removed = Vec::new();
    let mut rest = Vec::with_capacity(kept.len() + 1);
    for [a, b] in kept.drain(..) {
        let (from, to) = (a.max(lo), b.min(hi));
        if to <= from {
            rest.push([a, b]);
            continue;
        }
        removed.push([from, to]);
        if from > a {
            rest.push([a, from]);
        }
        if b > to {
            rest.push([to, b]);
        }
    }
    *kept = rest;
    removed
}

/// The parameters of `chord` whose cutter centre comes closer than `reach`
/// to the withheld `stretch`, past path length `after` along the pass when
/// given. A curved chord is reached whole.
fn reached(chord: &Chord, stretch: &[Point2], reach: f64, after: Option<f64>) -> Vec<[f64; 2]> {
    let segments = || stretch.windows(2).map(|pair| [pair[0], pair[1]]);
    if chord.curve.is_some() {
        if after.is_some_and(|after| chord.s + chord.length <= after) {
            return Vec::new();
        }
        // Its chords lie within a chord error of it.
        let near = chord.plane.windows(2).any(|line| {
            segments().any(|segment| {
                near_interval([line[0], line[1]], segment, reach + FLATTEN_MM).is_some()
            })
        });
        return if near { vec![[0.0, 1.0]] } else { Vec::new() };
    }
    let floor = match after {
        None => 0.0,
        Some(after) if chord.length > 0.0 => (after - chord.s) / chord.length,
        Some(after) if chord.s > after => 0.0,
        Some(_) => return Vec::new(),
    };
    let line = [chord.plane[0], chord.plane[1]];
    segments()
        .filter_map(|segment| {
            let [lo, hi] = near_interval(line, segment, reach)?;
            let lo = lo.max(floor);
            (lo < hi).then_some([lo, hi])
        })
        .collect()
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

/// The piece made of consecutive chord parts of `piece`, or `None` when it
/// does not move while cutting. A new end lies on a straight chord and is a
/// cut end.
fn stretch(piece: &ResolvedPass, run: &[(usize, [f64; 2])]) -> Option<ResolvedPass> {
    #[derive(Clone, Copy)]
    enum Pose {
        Original(usize),
        On(usize, f64),
    }
    let (&(first, [start, _]), &(last, [_, end])) = (run.first()?, run.last()?);
    let chord_length = |k: usize| {
        piece.curves.get(k).map_or_else(
            || piece.samples[k].tip.distance(piece.samples[k + 1].tip),
            Curve3::length,
        )
    };
    let length: f64 = run
        .iter()
        .map(|&(k, [a, b])| (b - a) * chord_length(k))
        .sum();
    let cuts = run
        .iter()
        .any(|&(k, _)| piece.samples[k + 1].kind.is_cutting());
    if !cuts || length <= 0.0 {
        return None;
    }
    let mut poses = vec![if start <= PARAMETER {
        Pose::Original(first)
    } else {
        Pose::On(first, start)
    }];
    poses.extend(run.iter().map(|&(k, [_, b])| {
        if b >= 1.0 - PARAMETER {
            Pose::Original(k + 1)
        } else {
            Pose::On(k, b)
        }
    }));
    let sample = |pose: Pose| -> PoseSample {
        match pose {
            Pose::Original(i) => piece.samples[i].clone(),
            Pose::On(k, t) => PoseSample {
                tip: piece.samples[k].tip.lerp(piece.samples[k + 1].tip, t),
                contact: None,
                ..piece.samples[k + 1].clone()
            },
        }
    };
    let samples: Vec<_> = poses.iter().map(|&pose| sample(pose)).collect();
    fn per_pose<T>(
        poses: &[Pose],
        empty: bool,
        original: impl Fn(usize) -> T,
        on: impl Fn(usize, f64) -> T,
    ) -> Vec<T> {
        if empty {
            return Vec::new();
        }
        poses
            .iter()
            .map(|&pose| match pose {
                Pose::Original(i) => original(i),
                Pose::On(k, t) => on(k, t),
            })
            .collect()
    }
    let curves = if piece.curves.is_empty() {
        Vec::new()
    } else {
        run.iter()
            .enumerate()
            .map(|(j, &(k, [a, b]))| {
                if a <= PARAMETER && b >= 1.0 - PARAMETER {
                    piece.curves[k]
                } else {
                    Curve3::Line {
                        from: samples[j].tip,
                        to: samples[j + 1].tip,
                    }
                }
            })
            .collect()
    };
    Some(ResolvedPass {
        info: piece.info,
        curves,
        guide_parameters: piece.guide_parameters.as_ref().map(|values| {
            per_pose(
                &poses,
                false,
                |i| values[i],
                |k, t| values[k] + (values[k + 1] - values[k]) * t,
            )
        }),
        axis_decisions: per_pose(
            &poses,
            piece.axis_decisions.is_empty(),
            |i| piece.axis_decisions[i],
            |k, _| piece.axis_decisions[k + 1],
        ),
        off_contact: per_pose(
            &poses,
            piece.off_contact.is_empty(),
            |i| piece.off_contact[i],
            |_, _| None,
        ),
        split_before: if first == 0 && start <= PARAMETER {
            piece.split_before
        } else {
            Some(SplitReason::PoseCollision)
        },
        split_after: if last + 2 == piece.samples.len() && end >= 1.0 - PARAMETER {
            piece.split_after
        } else {
            Some(SplitReason::PoseCollision)
        },
        samples,
    })
}

#[cfg(test)]
mod tests {
    use chipwise_geom::{Point3, Unit3};
    use chipwise_toolpath::{Feed, MoveKind, MoveTag, OpId, PoseSample};

    use super::{PlanError, PlanErrorKind, ResolvedPass, SplitReason, Stage, Stop};
    use crate::pattern::PassInfo;

    fn carry(
        authored: &[ResolvedPass],
        trimmed: &[ResolvedPass],
        radius: f64,
    ) -> Result<Vec<ResolvedPass>, Stop> {
        super::carry(authored, trimmed, radius, &|| Ok(()))
    }

    const RADIUS: f64 = 1.0;
    /// Centre distance within which two cutters of [RADIUS] overlap, with
    /// the chord error allowance.
    const REACH: f64 = 2.0 * RADIUS + 2.0 * super::FLATTEN_MM;
    const XS: [f64; 6] = [0.0, 4.0, 8.0, 12.0, 16.0, 20.0];

    /// How far along x past a withheld stretch a cutter `offset` across
    /// from it overlaps a cutter on it.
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

    /// The row with x in (8, 12) trimmed, as a collision leaves it.
    fn trimmed_row(id: u32, y: f64, z: f64) -> [ResolvedPass; 2] {
        let mut left = row(id, &XS[..3], y, z);
        left.split_after = Some(SplitReason::PoseCollision);
        let mut right = row(id, &XS[3..], y, z);
        right.split_before = Some(SplitReason::PoseCollision);
        [left, right]
    }

    fn assert_extents(passes: &[ResolvedPass], id: u32, expected: &[[f64; 2]]) {
        let found: Vec<_> = passes
            .iter()
            .filter(|pass| pass.info.id == id)
            .map(|pass| {
                let xs = pass.samples.iter().map(|sample| sample.tip.x);
                [
                    xs.clone().fold(f64::INFINITY, f64::min),
                    xs.fold(f64::NEG_INFINITY, f64::max),
                ]
            })
            .collect();
        assert_eq!(found.len(), expected.len(), "pass {id}: {found:?}");
        for (found, expected) in found.iter().zip(expected) {
            assert!(
                (found[0] - expected[0]).abs() < 1e-9 && (found[1] - expected[1]).abs() < 1e-9,
                "pass {id}: {found:?} != {expected:?}"
            );
        }
    }

    #[test]
    fn a_trimmed_stretch_is_left_out_of_every_level_below_it_and_none_above() {
        let authored = [
            row(0, &XS, 0.0, 2.0),
            row(1, &XS, 0.0, 1.0),
            row(2, &XS, 0.0, 0.0),
        ];
        let [left, right] = trimmed_row(1, 0.0, 1.0);
        let trimmed = [authored[0].clone(), left, right, authored[2].clone()];

        let carried = carry(&authored, &trimmed, RADIUS).unwrap();

        // The cutter below overlaps a cutter on the stretch within one
        // cutter diameter of it, so x in (8 - REACH, 12 + REACH) is left
        // out. The trimmed row resumes past its own stretch.
        assert_extents(&carried, 0, &[[0.0, 20.0]]);
        assert_extents(&carried, 1, &[[0.0, 8.0], [12.0, 20.0]]);
        assert_extents(&carried, 2, &[[0.0, 8.0 - REACH], [12.0 + REACH, 20.0]]);
        let lower: Vec<_> = carried.iter().filter(|pass| pass.info.id == 2).collect();
        assert_eq!(lower[0].split_before, None);
        assert_eq!(lower[0].split_after, Some(SplitReason::PoseCollision));
        assert_eq!(lower[1].split_before, Some(SplitReason::PoseCollision));
        assert_eq!(lower[1].split_after, None);
        // The new ends lie on the authored chords.
        assert!(
            lower
                .iter()
                .flat_map(|pass| &pass.samples)
                .all(|sample| sample.tip.y == 0.0 && sample.tip.z == 0.0)
        );
    }

    #[test]
    fn a_carried_stretch_carries_on_down_and_stops_past_a_cutter() {
        // Each level steps sideways, as down a sloping wall. Level 2 is out
        // of reach of the trimmed stretch itself, so only the stretch carried
        // into level 1 reaches it; level 3 is just out of reach of level 2.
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

        let carried = carry(&authored, &trimmed, RADIUS).unwrap();

        let spread = spread(step);
        assert_extents(&carried, 1, &[[0.0, 8.0 - spread], [12.0 + spread, 20.0]]);
        assert_extents(
            &carried,
            2,
            &[[0.0, 8.0 - 2.0 * spread], [12.0 + 2.0 * spread, 20.0]],
        );
        assert_extents(&carried, 3, &[[0.0, 20.0]]);
    }

    #[test]
    fn at_its_own_level_only_a_later_cut_relies_on_a_trimmed_stretch() {
        let step = 1.5;
        let spread = spread(step);
        // Pass 5 runs out along y = 10 and back along y = 11.5, so its
        // return relies on its own trimmed stretch. The stretch just past
        // the gap does not: its entry clears what the stretch left.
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

        let carried = carry(&authored, &trimmed, RADIUS).unwrap();

        // The pass cut before the trimmed one keeps its cut; the one after
        // loses what overlaps the stretch.
        assert_extents(&carried, 0, &[[0.0, 20.0]]);
        assert_extents(&carried, 1, &[[0.0, 8.0], [12.0, 20.0]]);
        assert_extents(&carried, 2, &[[0.0, 8.0 - spread], [12.0 + spread, 20.0]]);
        let returning: Vec<_> = carried.iter().filter(|pass| pass.info.id == 5).collect();
        assert_eq!(returning.len(), 3);
        let [first, second, third] = [0, 1, 2].map(|i| &returning[i].samples);
        assert_eq!(first.last().unwrap().tip, Point3::new(8.0, 10.0, 0.0));
        assert_eq!(second[0].tip, Point3::new(12.0, 10.0, 0.0));
        let turn = second.last().unwrap().tip;
        assert!(
            (turn.x - (12.0 + spread)).abs() < 1e-9 && turn.y == 10.0 + step,
            "{turn:?}"
        );
        let resume = third[0].tip;
        assert!(
            (resume.x - (8.0 - spread)).abs() < 1e-9 && resume.y == 10.0 + step,
            "{resume:?}"
        );
        assert_eq!(
            third.last().unwrap().tip,
            Point3::new(0.0, 10.0 + step, 0.0)
        );
    }

    #[test]
    fn a_stretch_trimmed_from_the_start_of_a_pass_carries_from_that_start() {
        // Level 0 keeps only x in [12, 20]; the row below reaches past the
        // start of level 0 on both sides.
        let step = 1.5;
        let mut kept = row(0, &XS[3..], 0.0, 1.0);
        kept.split_before = Some(SplitReason::PoseCollision);
        let below = row(1, &[-8.0, -4.0, 0.0, 4.0, 8.0, 12.0, 16.0, 20.0], step, 0.0);
        let authored = [row(0, &XS, 0.0, 1.0), below.clone()];

        let carried = carry(&authored, &[kept, below], RADIUS).unwrap();

        let ends: Vec<_> = carried
            .iter()
            .filter(|pass| pass.info.id == 1)
            .map(|pass| [pass.samples[0].tip.x, pass.samples.last().unwrap().tip.x])
            .collect();
        assert_eq!(ends.len(), 2, "{ends:?}");
        assert_eq!(ends[0][0], -8.0);
        assert!((ends[0][1] + spread(step)).abs() < 1e-9, "{ends:?}");
        assert!(
            (ends[1][0] - (12.0 + spread(step))).abs() < 1e-9,
            "{ends:?}"
        );
        assert_eq!(ends[1][1], 20.0);
    }

    #[test]
    fn nothing_trimmed_keeps_every_piece_unchanged() {
        let authored = [row(0, &XS, 0.0, 1.0), row(1, &XS, 0.0, 0.0)];
        assert_eq!(carry(&authored, &authored, RADIUS).unwrap(), authored);
    }

    #[test]
    fn cuts_whose_reliance_is_unknown_are_refused() {
        let authored = [row(0, &XS, 0.0, 1.0), row(1, &XS, 0.0, 0.0)];
        // A kept cut off the authored chords.
        let moved = [row(0, &XS, 0.5, 1.0), authored[1].clone()];
        let refusal = carry(&authored, &moved, RADIUS).unwrap_err();
        assert!(
            matches!(refusal, Stop::Unknown { at: Some(at), .. } if at == Point3::new(0.0, 0.5, 1.0)),
            "{refusal:?}"
        );
        // A stretch even the authored cut leaves out.
        let mut gapped = authored.clone();
        gapped[0].split_after = Some(SplitReason::SweepCollision);
        assert!(carry(&gapped, &authored, RADIUS).is_err());
        // No common levels.
        let mut tilted = authored.clone();
        tilted[1].samples[2].axis = Unit3::X;
        assert!(carry(&tilted, &tilted, RADIUS).is_err());
    }

    #[test]
    fn a_cancelled_carry_stops_with_the_cancellation() {
        let authored = [row(0, &XS, 0.0, 1.0), row(1, &XS, 0.0, 0.0)];
        let [left, right] = trimmed_row(0, 0.0, 1.0);
        let trimmed = [left, right, authored[1].clone()];
        let cancelled = || {
            Err(PlanError::new(
                &OpId("op".into()),
                Stage::Clearance,
                None,
                PlanErrorKind::Cancelled,
                "Cancelled.",
            ))
        };
        let stop = super::carry(&authored, &trimmed, RADIUS, &cancelled).unwrap_err();
        assert!(
            matches!(&stop, Stop::Cancelled(error) if error.kind == PlanErrorKind::Cancelled),
            "{stop:?}"
        );
        // Nothing to carry asks nothing.
        assert!(super::carry(&authored, &authored, RADIUS, &cancelled).is_ok());
    }
}
