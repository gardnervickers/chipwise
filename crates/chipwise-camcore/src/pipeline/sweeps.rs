//! Batch independent motions while retaining per-motion reports and work counts.

use chipwise_contact::{
    ClearanceScene, ContactError, PoseCurve, SweepOptions, ToolPose, swept_clearance_batch,
    swept_gouge_batch,
};
use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Curve3, Unit3};

use super::{PlanWork, resolve::bad_parameter};

pub(crate) enum SweepBlock {
    Collision(f64),
    Gouge(f64),
}

impl SweepBlock {
    pub(crate) fn parameter(self) -> f64 {
        match self {
            Self::Collision(s) | Self::Gouge(s) => s,
        }
    }
}

pub(crate) type MotionCheck = (Result<Option<SweepBlock>, ContactError>, PlanWork);

/// Shortest piece, in mm of material travel, that a long motion is split
/// into.
const MIN_PIECE_MM: f64 = 8.0;
/// Most pieces one motion is split into.
const MAX_PIECES: usize = 64;

/// One parameter interval of a motion, as a motion of its own.
pub(crate) struct Piece<'a, C: ?Sized> {
    curve: &'a C,
    from: f64,
    to: f64,
}

impl<'a, C: PoseCurve + ?Sized> Piece<'a, C> {
    /// `curve` cut into `count` pieces of equal parameter span.
    pub(crate) fn split(curve: &'a C, count: usize) -> impl Iterator<Item = Self> {
        (0..count).map(move |i| Self {
            curve,
            from: if i == 0 { 0.0 } else { i as f64 / count as f64 },
            to: if i + 1 == count {
                1.0
            } else {
                (i + 1) as f64 / count as f64
            },
        })
    }

    /// The part of `curve` between parameters `from` and `to`.
    pub(crate) fn between(curve: &'a C, from: f64, to: f64) -> Self {
        Self { curve, from, to }
    }

    fn whole(&self) -> bool {
        self.from == 0.0 && self.to == 1.0
    }

    fn at(&self, s: f64) -> f64 {
        if self.whole() {
            s
        } else {
            self.from + s * (self.to - self.from)
        }
    }
}

impl<C: PoseCurve + ?Sized> PoseCurve for Piece<'_, C> {
    fn pose(&self, s: f64) -> ToolPose {
        self.curve.pose(self.at(s))
    }

    fn displacement_bound(&self, s0: f64, s1: f64) -> f64 {
        self.curve.displacement_bound(self.at(s0), self.at(s1))
    }

    fn covered_radius(&self) -> Option<f64> {
        self.curve.covered_radius()
    }

    fn fixed_curve(&self) -> Option<(Curve3, Unit3)> {
        let (curve, axis) = self.curve.fixed_curve()?;
        if self.whole() {
            return Some((curve, axis));
        }
        // Only a straight motion is split.
        let Curve3::Line { .. } = curve else {
            return None;
        };
        Curve3::line(self.pose(0.0).tip, self.pose(1.0).tip)
            .ok()
            .map(|line| (line, axis))
    }

    fn fixed_axis_bounds(&self) -> Option<(Aabb3, Unit3)> {
        // The whole motion's bounds enclose any part of it.
        self.curve.fixed_axis_bounds()
    }
}

/// Whether `curve` may be swept in pieces: a straight or free-axis motion.
fn splits<C: PoseCurve + ?Sized>(curve: &C) -> bool {
    curve
        .fixed_curve()
        .is_none_or(|(curve, _)| matches!(curve, Curve3::Line { .. }))
}

/// How many pieces of about [MIN_PIECE_MM] one motion swept alone is split
/// into, so its sweep runs in parallel; at most 16, and 1 for a motion
/// shorter than two pieces or one that does not split.
pub(crate) fn piece_count<C: PoseCurve + ?Sized>(curve: &C) -> usize {
    let length = curve.displacement_bound(0.0, 1.0);
    if splits(curve) && length.is_finite() && length > 2.0 * MIN_PIECE_MM {
        ((length / MIN_PIECE_MM).ceil() as usize).min(16)
    } else {
        1
    }
}

/// How many pieces each motion is swept in. A motion far longer than the
/// batch's median is split into pieces of about the median's length, but
/// no shorter than [MIN_PIECE_MM], so one long motion does not hold up a
/// batch that runs in parallel. Only straight or free-axis motions split.
/// The counts depend only on the batch's geometry.
fn piece_counts<C: PoseCurve>(curves: &[C]) -> Vec<usize> {
    let lengths: Vec<f64> = curves
        .iter()
        .map(|curve| curve.displacement_bound(0.0, 1.0))
        .collect();
    let mut sorted: Vec<f64> = lengths.iter().copied().filter(|l| l.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let target = median.max(MIN_PIECE_MM);
    curves
        .iter()
        .zip(lengths)
        .map(|(curve, length)| {
            if splits(curve) && length.is_finite() && length > 4.0 * target {
                ((length / target).ceil() as usize).min(MAX_PIECES)
            } else {
                1
            }
        })
        .collect()
}

/// Only motions that clear assembly collision go on to check cutting gouge.
/// The caller accounts for work when it consumes each result.
///
/// Long motions are swept in pieces ([piece_counts]). A motion whose pieces
/// all clear is clear; any other result is taken from a sweep of the whole
/// motion, so a refusal and its parameter are the same as without pieces.
pub(crate) fn scene_sweeps<C: PoseCurve>(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curves: &[C],
    options: SweepOptions,
    gouge_tolerance: f64,
) -> Vec<MotionCheck> {
    let counts = piece_counts(curves);
    if counts.iter().all(|&count| count == 1) {
        return whole_sweeps(scene, assembly, curves, options, gouge_tolerance);
    }
    let pieces: Vec<_> = curves
        .iter()
        .zip(&counts)
        .flat_map(|(curve, &count)| Piece::split(curve, count))
        .collect();
    let mut checked = whole_sweeps(scene, assembly, &pieces, options, gouge_tolerance).into_iter();
    curves
        .iter()
        .zip(counts)
        .map(|(curve, count)| {
            let parts: Vec<_> = checked.by_ref().take(count).collect();
            if count > 1 && parts.iter().any(|(result, _)| !matches!(result, Ok(None))) {
                return whole_sweeps(
                    scene,
                    assembly,
                    std::slice::from_ref(curve),
                    options,
                    gouge_tolerance,
                )
                .pop()
                .expect("one result per motion");
            }
            parts
                .into_iter()
                .reduce(|(_, mut work), (result, part)| {
                    work.swept_checks += part.swept_checks;
                    work.sweep_evaluations += part.sweep_evaluations;
                    (result, work)
                })
                .expect("one result per motion")
        })
        .collect()
}

fn whole_sweeps<C: PoseCurve>(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curves: &[C],
    options: SweepOptions,
    gouge_tolerance: f64,
) -> Vec<MotionCheck> {
    if curves.is_empty() {
        return Vec::new();
    }
    let mut gouge_inputs = Vec::new();
    let mut results: Vec<_> = swept_clearance_batch(scene, assembly, curves, options)
        .into_iter()
        .zip(curves)
        .enumerate()
        .map(|(i, (report, curve))| match report {
            Err(error) => (Err(error), PlanWork::default()),
            Ok(report) => {
                let block = bad_parameter(report.status).map(SweepBlock::Collision);
                if block.is_none() {
                    gouge_inputs.push((i, curve));
                }
                (
                    Ok(block),
                    PlanWork {
                        swept_checks: 1,
                        sweep_evaluations: report.evaluations,
                        ..PlanWork::default()
                    },
                )
            }
        })
        .collect();
    if !gouge_inputs.is_empty() {
        let gouge_curves: Vec<_> = gouge_inputs.iter().map(|&(_, curve)| curve).collect();
        let reports = swept_gouge_batch(
            scene,
            assembly,
            &gouge_curves,
            SweepOptions {
                tolerance: gouge_tolerance,
                ..options
            },
        );
        for ((i, _), report) in gouge_inputs.into_iter().zip(reports) {
            let (outcome, work) = &mut results[i];
            *outcome = report.map(|report| {
                work.swept_checks += 1;
                work.sweep_evaluations += report.evaluations;
                bad_parameter(report.status).map(SweepBlock::Gouge)
            });
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use chipwise_contact::LinearMove;
    use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape};
    use chipwise_geom::{FaceId, FaceInfo, Point3, SurfaceHint, TriMesh};

    use super::*;

    fn block(min: Point3, max: Point3) -> TriMesh {
        let verts = (0..8)
            .map(|i| {
                Point3::new(
                    if i & 1 == 0 { min.x } else { max.x },
                    if i & 2 == 0 { min.y } else { max.y },
                    if i & 4 == 0 { min.z } else { max.z },
                )
            })
            .collect();
        let faces = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 6],
            [5, 7, 6],
            [0, 1, 4],
            [1, 5, 4],
            [2, 6, 3],
            [3, 6, 7],
            [0, 4, 2],
            [2, 4, 6],
            [1, 3, 5],
            [3, 7, 5],
        ];
        let face_of = vec![FaceId(0); faces.len()];
        let info = vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }];
        TriMesh::new(verts, faces, face_of, info, Default::default()).unwrap()
    }

    /// Long motions among short ones are swept in pieces. A clear one stays
    /// clear, and a blocked one reports exactly what a whole sweep reports.
    #[test]
    fn pieces_of_a_long_motion_agree_with_the_whole_motion() {
        let part = block(Point3::new(-1.0, -1.0, -5.0), Point3::new(1.0, 1.0, 0.0));
        let mut scene = ClearanceScene::new();
        scene.add_part("block", &part, 0.0, 0.0).unwrap();
        let assembly = Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 2.0 }, 4.0).unwrap(),
            AssemblyGeometry {
                stickout: 10.0,
                shank_diameter: 2.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap();
        let line = |from: Point3, to: Point3| {
            LinearMove::new(
                ToolPose {
                    tip: from,
                    axis: Unit3::Z,
                },
                ToolPose {
                    tip: to,
                    axis: Unit3::Z,
                },
                &assembly,
            )
            .unwrap()
        };
        let mut moves: Vec<_> = (0..6)
            .map(|i| {
                let y = 10.0 + f64::from(i);
                line(Point3::new(0.0, y, 1.0), Point3::new(1.0, y, 1.0))
            })
            .collect();
        moves.push(line(
            Point3::new(-60.0, 0.0, 3.0),
            Point3::new(60.0, 0.0, 3.0),
        ));
        moves.push(line(
            Point3::new(-60.0, 0.0, -1.0),
            Point3::new(60.0, 0.0, -1.0),
        ));
        let counts = piece_counts(&moves);
        assert!(counts[..6].iter().all(|&count| count == 1));
        assert!(counts[6] > 1 && counts[7] > 1, "{counts:?}");
        let options = SweepOptions::default();
        let split = scene_sweeps(&scene, &assembly, &moves, options, 0.01);
        let whole = whole_sweeps(&scene, &assembly, &moves, options, 0.01);
        let outcome = |check: &MotionCheck| match &check.0 {
            Ok(None) => Some(None),
            Ok(Some(SweepBlock::Collision(s))) => Some(Some(("collision", s.to_bits()))),
            Ok(Some(SweepBlock::Gouge(s))) => Some(Some(("gouge", s.to_bits()))),
            Err(_) => None,
        };
        for (a, b) in split.iter().zip(&whole) {
            assert_eq!(outcome(a), outcome(b));
        }
        assert_eq!(outcome(&split[6]), Some(None));
        assert!(matches!(outcome(&split[7]), Some(Some(_))));
    }
}
