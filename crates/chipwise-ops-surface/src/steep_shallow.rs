//! Steep and shallow finishing: one operation's selection split at a
//! crossover slope, levels on the steep band and rows on the shallow one,
//! joined into one toolpath.
//!
//! Slopes are angles between the contact normal and the chart's nominal
//! axis, as [`Selection::slope`] measures them, so the split follows the
//! operation's frame. Each band keeps the rest of the selection and only
//! narrows its slopes. A band whose slopes miss the selection's is empty
//! before anything plans. A planned band is empty only when it had nothing
//! to cut ([`had_nothing_to_cut`]). Every other failure of either band,
//! including motion that clearance or fixtures removed, a collision or a
//! cancellation, is the operation's. The steep band plans first, and its
//! failure is reported first.

use std::f64::consts::{FRAC_PI_2, PI};

use chipwise_camcore::{
    pipeline::{PlanError, PlanErrorKind},
    select::Selection,
};
use chipwise_geom::Unit3;
use chipwise_toolpath::{Clearance, MoveTag, Pose, RepositionReason, Span, Toolpath};

/// The crossover and overlap, in radians from the chart's nominal axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlopeSplit {
    crossover: f64,
    overlap: f64,
}

/// Why a split cannot be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidSplit {
    /// The crossover or overlap is not between 0 and 90 degrees.
    Angle,
    /// The selection's own slope range is reversed, not finite or outside
    /// [0, π], or misses the entire finishing range [0, π/2].
    Selection,
}

/// One of the two bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slope {
    /// From half the overlap below the crossover up to upright.
    Steep,
    /// From flat to half the overlap above the crossover.
    Shallow,
}

/// What each band holds, with at least one band present.
#[derive(Debug, Clone, PartialEq)]
pub enum Bands<T> {
    /// Both bands, steep first.
    Both {
        /// The steep band.
        steep: T,
        /// The shallow band.
        shallow: T,
    },
    /// Only the steep band.
    Steep(T),
    /// Only the shallow band.
    Shallow(T),
}

impl<T> Bands<T> {
    fn from_parts(steep: Option<T>, shallow: Option<T>) -> Option<Self> {
        match (steep, shallow) {
            (Some(steep), Some(shallow)) => Some(Self::Both { steep, shallow }),
            (Some(steep), None) => Some(Self::Steep(steep)),
            (None, Some(shallow)) => Some(Self::Shallow(shallow)),
            (None, None) => None,
        }
    }

    /// The steep band, if present.
    pub fn steep(&self) -> Option<&T> {
        match self {
            Self::Both { steep, .. } | Self::Steep(steep) => Some(steep),
            Self::Shallow(_) => None,
        }
    }

    /// The shallow band, if present.
    pub fn shallow(&self) -> Option<&T> {
        match self {
            Self::Both { shallow, .. } | Self::Shallow(shallow) => Some(shallow),
            Self::Steep(_) => None,
        }
    }
}

impl SlopeSplit {
    /// A split at `crossover` degrees from flat, with bands overlapping by
    /// `overlap` degrees about it. Both must lie in [0, 90].
    pub fn from_degrees(crossover: f64, overlap: f64) -> Result<Self, InvalidSplit> {
        if !(0.0..=90.0).contains(&crossover) || !(0.0..=90.0).contains(&overlap) {
            return Err(InvalidSplit::Angle);
        }
        // Upright converts to a hair past the steep band's top; hold it there.
        Ok(Self {
            crossover: crossover.to_radians().min(FRAC_PI_2),
            overlap: overlap.to_radians(),
        })
    }

    /// The selection split into its bands. A band is present only where its
    /// slopes meet the selection's; its range is that intersection, closed,
    /// held to flat through upright, and never wider than the selection's.
    /// A selection may extend into undercuts up to π. Only its intersection
    /// with the finishing range from flat to upright contributes.
    pub fn bands(&self, selection: &Selection) -> Result<Bands<Selection>, InvalidSplit> {
        let (low, high) = selection.slope.unwrap_or((0.0, FRAC_PI_2));
        let upright = FRAC_PI_2.max(90f64.to_radians());
        if !(0.0 <= low && low <= high && high <= PI && low <= upright) {
            return Err(InvalidSplit::Selection);
        }
        let (low, high) = (low.min(FRAC_PI_2), high.min(FRAC_PI_2));
        let half = self.overlap / 2.0;
        let band = |from: f64, to: f64| {
            let (from, to) = (from.max(low), to.min(high));
            (from <= to).then(|| Selection {
                slope: Some((from, to)),
                ..selection.clone()
            })
        };
        // The bands cover every slope from flat to upright between them, so
        // an ordered selection within that range meets at least one.
        Bands::from_parts(
            band(self.crossover - half, FRAC_PI_2),
            band(0.0, self.crossover + half),
        )
        .ok_or(InvalidSplit::Selection)
    }
}

/// Whether a band's failure means it had nothing to cut: its pattern made no
/// motion, or resolution proved every sample of it outside the band's
/// selection ([`PlanError::outside_selection`]). Motion removed for any other
/// reason, or judged on a contact or position resolution could not find,
/// carries no proof and fails, as does every other refusal.
pub fn had_nothing_to_cut(error: &PlanError) -> bool {
    match error.kind {
        PlanErrorKind::RegionEmpty => true,
        PlanErrorKind::MotionRemoved => {
            error.outside_selection.is_some() && error.left_out.is_empty()
        }
        _ => false,
    }
}

/// Plan each present band with `plan`, steep first. `cause` gives the
/// planning error behind a caller's error, if any. A band that generated
/// nothing is left out; if no band remains, the first band's error is
/// returned. Any other failure is returned as soon as it occurs.
pub fn plan_bands<T, E>(
    bands: &Bands<Selection>,
    mut plan: impl FnMut(Slope, &Selection) -> Result<T, E>,
    cause: impl Fn(&E) -> Option<&PlanError>,
) -> Result<Bands<T>, E> {
    let mut empty = None;
    let mut run = |slope, selection: Option<&Selection>| {
        let Some(selection) = selection else {
            return Ok(None);
        };
        match plan(slope, selection) {
            Ok(planned) => Ok(Some(planned)),
            Err(error) if cause(&error).is_some_and(had_nothing_to_cut) => {
                empty.get_or_insert(error);
                Ok(None)
            }
            Err(error) => Err(error),
        }
    };
    let steep = run(Slope::Steep, bands.steep())?;
    let shallow = run(Slope::Shallow, bands.shallow())?;
    match (Bands::from_parts(steep, shallow), empty) {
        (Some(bands), _) => Ok(bands),
        (None, Some(error)) => Err(error),
        (None, None) => unreachable!("a present band either planned or generated nothing"),
    }
}

/// Where the second path's spans and pass IDs sit in a joined path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shift {
    /// Added to each span index of the second path.
    pub spans: usize,
    /// Added to each pass ID of the second path.
    pub passes: u32,
    /// The index of the reposition between the paths, if one was needed.
    pub connector: Option<usize>,
}

impl Shift {
    /// The joined index of the second path's span `index`, which a
    /// diagnostic may name past the path's own spans.
    pub fn span(&self, index: usize) -> Result<usize, JoinError> {
        index.checked_add(self.spans).ok_or(JoinError::Spans)
    }

    /// The joined ID of the second path's pass `id`, which a diagnostic may
    /// name though no move is tagged with it.
    pub fn pass(&self, id: u32) -> Result<u32, JoinError> {
        id.checked_add(self.passes).ok_or(JoinError::PassIds)
    }
}

/// Why two paths cannot be joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    /// The paths belong to different operations.
    Operation,
    /// The paths use different tools.
    Tool,
    /// The second path's pass IDs do not fit after the first's.
    PassIds,
    /// A span index of the second path does not fit after the first's.
    Spans,
    /// The tool axes at the join point in opposite directions.
    Transition,
}

/// One toolpath that runs `first`, then `then`. Pass IDs of `then` move past
/// every ID `first` uses, in its moves or in `first_passes`, the IDs its
/// diagnostics name. Where `first` ends at another pose than `then` starts,
/// the tool crosses on a plane normal to the mean of the two tool axes,
/// through whichever end stands higher along it.
pub fn join(
    mut first: Toolpath,
    mut then: Toolpath,
    first_passes: impl IntoIterator<Item = u32>,
) -> Result<(Toolpath, Shift), JoinError> {
    if first.op != then.op {
        return Err(JoinError::Operation);
    }
    if first.tool != then.tool {
        return Err(JoinError::Tool);
    }
    let mut used = first_passes.into_iter().max();
    for_each_tag(&mut first.spans, |tag| used = used.max(tag.pass));
    let passes = match used {
        Some(id) => id.checked_add(1).ok_or(JoinError::PassIds)?,
        None => 0,
    };
    let mut overflow = false;
    for_each_tag(&mut then.spans, |tag| {
        if let Some(id) = &mut tag.pass {
            match id.checked_add(passes) {
                Some(shifted) => *id = shifted,
                None => overflow = true,
            }
        }
    });
    if overflow {
        return Err(JoinError::PassIds);
    }
    let connector = match (first.end_pose(), then.start_pose()) {
        (Some(from), Some(to)) if from != to => {
            first.spans.push(crossing(from, to)?);
            Some(first.spans.len() - 1)
        }
        _ => None,
    };
    let shift = Shift {
        spans: first.spans.len(),
        passes,
        connector,
    };
    first.spans.append(&mut then.spans);
    first.tolerance.merge(&then.tolerance);
    Ok((first, shift))
}

fn crossing(from: Pose, to: Pose) -> Result<Span, JoinError> {
    let normal = if from.axis == to.axis {
        from.axis
    } else {
        Unit3::new(from.axis.get() + to.axis.get()).ok_or(JoinError::Transition)?
    };
    let height = |pose: &Pose| pose.tip.dot(normal.get());
    let point = if height(&from) >= height(&to) {
        from.tip
    } else {
        to.tip
    };
    Ok(Span::Reposition {
        from,
        to,
        via: Clearance::Plane { point, normal },
        reason: RepositionReason::BetweenPasses,
    })
}

fn for_each_tag(spans: &mut [Span], mut visit: impl FnMut(&mut MoveTag)) {
    for span in spans {
        match span {
            Span::ConstantAxis { moves, .. } => moves.iter_mut().for_each(|m| visit(&mut m.tag)),
            Span::Spline { tag, .. } => visit(tag),
            Span::Simultaneous { samples, .. } => {
                samples.iter_mut().for_each(|sample| visit(&mut sample.tag))
            }
            Span::Cycle { .. } | Span::Reposition { .. } | Span::Event(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use chipwise_camcore::{
        pipeline::{SelectionTrim, Stage},
        select::{Avoid, AvoidGeometry, Target},
    };
    use chipwise_geom::{
        Curve3, FaceId, Point3, Vec3,
        tolerance::{ToleranceStage, ToleranceUse},
    };
    use chipwise_toolpath::{Feed, Move, MoveKind, OpId, PoseSample, ToolId};

    use super::*;

    fn degrees(range: (f64, f64)) -> Option<(f64, f64)> {
        Some((range.0.to_radians(), range.1.to_radians()))
    }

    /// A selection whose every other filter must survive the split.
    fn selection(slope: Option<(f64, f64)>) -> Selection {
        Selection {
            target: Target::Faces(vec![FaceId(3), FaceId(7)]),
            avoid: vec![Avoid {
                name: "clamp".into(),
                geometry: AvoidGeometry::ProtectedFaces(vec![FaceId(9)]),
                clearance: 0.25,
            }],
            slope,
            height: Some((-4.0, 2.0)),
            ..Selection::default()
        }
    }

    fn slopes(bands: &Bands<Selection>) -> [Option<(f64, f64)>; 2] {
        [bands.steep(), bands.shallow()].map(|band| band.map(|band| band.slope.unwrap()))
    }

    #[test]
    fn bands_narrow_only_the_slopes_and_meet_at_the_overlap() {
        let split = SlopeSplit::from_degrees(45.0, 5.0).unwrap();
        let (crossover, half) = (45f64.to_radians(), 5f64.to_radians() / 2.0);
        let bands = split.bands(&selection(None)).unwrap();
        assert_eq!(
            slopes(&bands),
            [
                Some((crossover - half, FRAC_PI_2)),
                Some((0.0, crossover + half))
            ]
        );
        for band in [bands.steep(), bands.shallow()] {
            let band = band.unwrap();
            assert_eq!(
                Selection {
                    slope: None,
                    ..band.clone()
                },
                selection(None)
            );
        }
        // A selection that already limits its slopes keeps its own limits
        // wherever they are tighter than a band's.
        let bands = split.bands(&selection(degrees((20.0, 70.0)))).unwrap();
        assert_eq!(
            slopes(&bands),
            [
                Some((crossover - half, 70f64.to_radians())),
                Some((20f64.to_radians(), crossover + half))
            ]
        );
    }

    #[test]
    fn a_band_that_misses_the_selection_is_absent_not_widened_or_invalid() {
        let split = SlopeSplit::from_degrees(45.0, 5.0).unwrap();
        let steep_only = split.bands(&selection(degrees((60.0, 80.0)))).unwrap();
        assert_eq!(steep_only, Bands::Steep(selection(degrees((60.0, 80.0)))));
        let shallow_only = split.bands(&selection(degrees((10.0, 20.0)))).unwrap();
        assert_eq!(
            shallow_only,
            Bands::Shallow(selection(degrees((10.0, 20.0))))
        );
        // At the edge of the overlap the band keeps the one slope both share.
        let edge = 45f64.to_radians() + 5f64.to_radians() / 2.0;
        let touching = split
            .bands(&selection(Some((edge, 60f64.to_radians()))))
            .unwrap();
        assert_eq!(slopes(&touching)[1], Some((edge, edge)));
        let beyond = split
            .bands(&selection(Some((edge.next_up(), 60f64.to_radians()))))
            .unwrap();
        assert!(matches!(beyond, Bands::Steep(_)), "{beyond:?}");
        // Zero overlap at either end of the range still leaves both bands,
        // one of them a single slope.
        let flat = SlopeSplit::from_degrees(0.0, 0.0).unwrap();
        assert_eq!(
            slopes(&flat.bands(&selection(None)).unwrap()),
            [Some((0.0, FRAC_PI_2)), Some((0.0, 0.0))]
        );
        let upright = SlopeSplit::from_degrees(90.0, 0.0).unwrap();
        let upright_split = 90f64.to_radians().min(FRAC_PI_2);
        assert_eq!(
            slopes(&upright.bands(&selection(None)).unwrap())[0],
            Some((upright_split, FRAC_PI_2))
        );
        // An overlap reaching past flat or upright stops there, and a
        // selection to 90 degrees, converted, is held at upright.
        let to_upright = degrees((0.0, 90.0));
        let half = 10f64.to_radians() / 2.0;
        for (crossover, expected) in [
            (0.0, [Some((0.0, FRAC_PI_2)), Some((0.0, half))]),
            (
                90.0,
                [
                    Some((upright_split - half, FRAC_PI_2)),
                    Some((0.0, FRAC_PI_2)),
                ],
            ),
        ] {
            let split = SlopeSplit::from_degrees(crossover, 10.0).unwrap();
            for slope in [None, to_upright] {
                assert_eq!(
                    slopes(&split.bands(&selection(slope)).unwrap()),
                    expected,
                    "{crossover} {slope:?}"
                );
            }
        }
    }

    #[test]
    fn wider_selections_intersect_the_finishable_slopes() {
        let split = SlopeSplit::from_degrees(45.0, 5.0).unwrap();
        for low in [0.0, 1.0, FRAC_PI_2] {
            let expected = split.bands(&selection(Some((low, FRAC_PI_2)))).unwrap();
            for high in [FRAC_PI_2 + 1e-3, PI] {
                let actual = split.bands(&selection(Some((low, high)))).unwrap();
                assert_eq!(slopes(&actual), slopes(&expected));
            }
        }
    }

    #[test]
    fn invalid_angles_and_selections_are_refused() {
        for (crossover, overlap) in [
            (-1.0, 5.0),
            (91.0, 5.0),
            (45.0, -0.5),
            (45.0, 91.0),
            (f64::NAN, 5.0),
            (45.0, f64::INFINITY),
        ] {
            assert_eq!(
                SlopeSplit::from_degrees(crossover, overlap),
                Err(InvalidSplit::Angle),
                "{crossover} {overlap}"
            );
        }
        let split = SlopeSplit::from_degrees(45.0, 5.0).unwrap();
        for slope in [
            Some((0.5, 0.4)),
            Some((f64::NAN, 0.4)),
            Some((0.1, f64::INFINITY)),
            Some((1.7, 1.8)),
            // Outside the core selection domain even though the range overlaps.
            Some((-0.1, 0.4)),
            Some((1.0, PI + 1e-3)),
        ] {
            assert_eq!(
                split.bands(&selection(slope)),
                Err(InvalidSplit::Selection),
                "{slope:?}"
            );
        }
    }

    /// A refusal as resolution words both kinds of empty result, at `stage`
    /// and `location`.
    fn refusal(kind: PlanErrorKind, stage: Stage, location: Option<Point3>) -> PlanError {
        PlanError::new(
            &OpId("finish".into()),
            stage,
            location,
            kind,
            "No continuous cutting motion remains in the selected region.",
        )
    }

    /// A band's refusal: located at a witness, except where the band had
    /// nothing to cut and resolution has none.
    fn error(kind: PlanErrorKind) -> PlanError {
        let location = (kind != PlanErrorKind::RegionEmpty).then(|| Point3::new(1.0, 2.0, 3.0));
        refusal(kind, Stage::Pattern, location)
    }

    fn err(kind: PlanErrorKind) -> Result<u32, PlanError> {
        Err(error(kind))
    }

    /// Removed motion as resolution reports it with no witness, with its
    /// proof that every sample lay outside the selection, by slope and by
    /// face, or without.
    fn removed(proven: bool) -> PlanError {
        let mut error = refusal(PlanErrorKind::MotionRemoved, Stage::Pattern, None);
        error.outside_selection = proven.then_some(SelectionTrim {
            slope: 12,
            faces: 3,
            ..SelectionTrim::default()
        });
        error
    }

    #[test]
    fn nothing_to_cut_is_no_motion_or_motion_proven_outside_the_selection() {
        use PlanErrorKind::{CollisionUnresolved, MotionRemoved, RegionEmpty};
        let at = Some(Point3::new(1.0, 2.0, 3.0));
        // Generated none, or proven to have kept none inside the selection.
        assert!(had_nothing_to_cut(&refusal(
            RegionEmpty,
            Stage::Pattern,
            None
        )));
        assert!(had_nothing_to_cut(&refusal(
            RegionEmpty,
            Stage::Pattern,
            at
        )));
        assert!(had_nothing_to_cut(&removed(true)));
        // Removed motion with no proof fails, though nothing locates what
        // removed it: a missing contact, a sliver, an unresolved interval.
        assert!(!had_nothing_to_cut(&removed(false)));
        // Clearance located what removed the motion; fixtures removed it at
        // the clearance stage.
        assert!(!had_nothing_to_cut(&refusal(
            MotionRemoved,
            Stage::Pattern,
            at
        )));
        assert!(!had_nothing_to_cut(&refusal(
            MotionRemoved,
            Stage::Clearance,
            None
        )));
        // Pieces the linker left out are a refusal of their own.
        let mut left_out = removed(true);
        left_out.left_out = vec![refusal(CollisionUnresolved, Stage::Linking, at)].into();
        assert!(!had_nothing_to_cut(&left_out));
        for kind in [
            CollisionUnresolved,
            PlanErrorKind::Cancelled,
            PlanErrorKind::InvalidInput,
            PlanErrorKind::NoAdmissibleEntry,
        ] {
            assert!(!had_nothing_to_cut(&refusal(kind, Stage::Pattern, None)));
        }
    }

    /// Plan both bands with each band's result taken from `results`, and
    /// the order in which the bands were asked for.
    fn planned(
        bands: &Bands<Selection>,
        results: [Result<u32, PlanError>; 2],
    ) -> (Result<Bands<u32>, PlanError>, Vec<Slope>) {
        let calls = RefCell::new(Vec::new());
        let result = plan_bands(
            bands,
            |slope, _| {
                calls.borrow_mut().push(slope);
                let index = usize::from(slope == Slope::Shallow);
                results[index].clone()
            },
            |error| Some(error),
        );
        (result, calls.into_inner())
    }

    #[test]
    fn only_a_band_with_no_motion_leaves_the_other_to_finish() {
        let both = SlopeSplit::from_degrees(45.0, 5.0)
            .unwrap()
            .bands(&selection(None))
            .unwrap();
        let (result, calls) = planned(&both, [Ok(1), Ok(2)]);
        assert_eq!(
            result.unwrap(),
            Bands::Both {
                steep: 1,
                shallow: 2
            }
        );
        assert_eq!(calls, [Slope::Steep, Slope::Shallow]);
        let (result, _) = planned(&both, [err(PlanErrorKind::RegionEmpty), Ok(2)]);
        assert_eq!(result.unwrap(), Bands::Shallow(2));
        let (result, _) = planned(&both, [Ok(1), err(PlanErrorKind::RegionEmpty)]);
        assert_eq!(result.unwrap(), Bands::Steep(1));
        let (result, _) = planned(&both, [Err(removed(true)), Ok(2)]);
        assert_eq!(result.unwrap(), Bands::Shallow(2));
        let (result, _) = planned(&both, [Ok(1), Err(removed(true))]);
        assert_eq!(result.unwrap(), Bands::Steep(1));
        // Nothing in either band is the steep band's refusal.
        let (result, calls) = planned(
            &both,
            [
                err(PlanErrorKind::RegionEmpty),
                err(PlanErrorKind::RegionEmpty),
            ],
        );
        assert_eq!(result.unwrap_err().kind, PlanErrorKind::RegionEmpty);
        assert_eq!(calls, [Slope::Steep, Slope::Shallow]);
        let (result, _) = planned(&both, [Err(removed(true)), err(PlanErrorKind::RegionEmpty)]);
        assert_eq!(result.unwrap_err(), removed(true));
    }

    /// Removed motion without proof that it lay outside the band fails the
    /// operation from either band, in either order, beside a band that
    /// planned or one with nothing to cut.
    #[test]
    fn unproven_removed_motion_in_either_band_fails_the_operation() {
        let both = SlopeSplit::from_degrees(45.0, 5.0)
            .unwrap()
            .bands(&selection(None))
            .unwrap();
        let bare = || Err(removed(false));
        let (result, calls) = planned(&both, [bare(), Ok(2)]);
        assert_eq!(result.unwrap_err(), removed(false));
        assert_eq!(calls, [Slope::Steep]);
        for other in [Ok(1), err(PlanErrorKind::RegionEmpty), Err(removed(true))] {
            let (result, calls) = planned(&both, [other, bare()]);
            assert_eq!(result.unwrap_err(), removed(false));
            assert_eq!(calls, [Slope::Steep, Slope::Shallow]);
        }
    }

    #[test]
    fn every_other_failure_of_either_band_fails_the_operation() {
        let both = SlopeSplit::from_degrees(45.0, 5.0)
            .unwrap()
            .bands(&selection(None))
            .unwrap();
        let failures = [
            PlanErrorKind::MotionRemoved,
            PlanErrorKind::CollisionUnresolved,
            PlanErrorKind::Cancelled,
            PlanErrorKind::NoAdmissibleEntry,
            PlanErrorKind::InvalidInput,
            PlanErrorKind::CutterTooLarge,
        ];
        for kind in failures.clone() {
            // A failed steep band stops before the shallow band plans.
            let (result, calls) = planned(&both, [err(kind.clone()), Ok(2)]);
            assert_eq!(result.unwrap_err().kind, kind);
            assert_eq!(calls, [Slope::Steep]);
            let (result, calls) = planned(&both, [Ok(1), err(kind.clone())]);
            assert_eq!(result.unwrap_err().kind, kind);
            assert_eq!(calls, [Slope::Steep, Slope::Shallow]);
            // An empty steep band does not hide the shallow band's failure.
            let (result, _) = planned(&both, [err(PlanErrorKind::RegionEmpty), err(kind.clone())]);
            assert_eq!(result.unwrap_err().kind, kind);
        }
        // With both failing, the steep band's failure is reported.
        let (result, _) = planned(
            &both,
            [
                err(PlanErrorKind::Cancelled),
                err(PlanErrorKind::MotionRemoved),
            ],
        );
        assert_eq!(result.unwrap_err().kind, PlanErrorKind::Cancelled);
        // A caller error with no planning cause is never an empty band.
        let result = plan_bands(&both, |_, _| Err::<u32, _>("no tool"), |_| None);
        assert_eq!(result, Err("no tool"));
    }

    #[test]
    fn an_absent_band_is_never_planned() {
        let split = SlopeSplit::from_degrees(45.0, 5.0).unwrap();
        let shallow = split.bands(&selection(degrees((0.0, 30.0)))).unwrap();
        let (result, calls) = planned(&shallow, [Ok(1), Ok(2)]);
        assert_eq!(result.unwrap(), Bands::Shallow(2));
        assert_eq!(calls, [Slope::Shallow]);
        let (result, _) = planned(&shallow, [Ok(1), err(PlanErrorKind::RegionEmpty)]);
        assert_eq!(result.unwrap_err().kind, PlanErrorKind::RegionEmpty);
        let steep = split.bands(&selection(degrees((60.0, 90.0)))).unwrap();
        let (result, calls) = planned(&steep, [Ok(1), Ok(2)]);
        assert_eq!(result.unwrap(), Bands::Steep(1));
        assert_eq!(calls, [Slope::Steep]);
    }

    fn cut(from: Point3, to: Point3, pass: Option<u32>) -> Move {
        Move {
            curve: Curve3::line(from, to).unwrap(),
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(100.0),
            tag: MoveTag {
                pass,
                ..MoveTag::default()
            },
        }
    }

    fn path(axis: Unit3, points: &[(Point3, Option<u32>)], contact: f64) -> Toolpath {
        let mut tolerance = ToleranceUse::default();
        tolerance.record(ToleranceStage::Contact, contact).unwrap();
        let moves = points
            .windows(2)
            .map(|pair| cut(pair[0].0, pair[1].0, pair[1].1))
            .collect();
        let samples = points
            .iter()
            .map(|&(tip, pass)| PoseSample {
                tip,
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(100.0),
                contact: None,
                tag: MoveTag {
                    pass,
                    ..MoveTag::default()
                },
            })
            .collect();
        Toolpath {
            op: OpId("finish".into()),
            tool: ToolId("ball".into()),
            spans: vec![
                Span::ConstantAxis { axis, moves },
                Span::Simultaneous {
                    samples,
                    rule: chipwise_toolpath::InterpRule::TipLinearAxisSlerp,
                },
            ],
            tolerance,
        }
    }

    fn passes(path: &Toolpath) -> Vec<Option<u32>> {
        let mut spans = path.spans.clone();
        let mut ids = Vec::new();
        for_each_tag(&mut spans, |tag| ids.push(tag.pass));
        ids
    }

    #[test]
    fn a_join_keeps_each_span_and_moves_the_second_paths_indices_past_the_first() {
        let z = Unit3::Z;
        let first = path(
            z,
            &[
                (Point3::new(0.0, 0.0, 5.0), None),
                (Point3::new(1.0, 0.0, 5.0), Some(0)),
                (Point3::new(2.0, 0.0, 5.0), Some(2)),
            ],
            0.01,
        );
        let then = path(
            z,
            &[
                (Point3::new(4.0, 1.0, 3.0), None),
                (Point3::new(5.0, 1.0, 3.0), Some(0)),
                (Point3::new(6.0, 1.0, 3.0), Some(1)),
            ],
            0.02,
        );
        // Diagnostics of the first path name pass 4, beyond its moves.
        let (joined, shift) = join(first.clone(), then.clone(), [4]).unwrap();
        assert_eq!(
            shift,
            Shift {
                spans: 3,
                passes: 5,
                connector: Some(2)
            }
        );
        assert_eq!(joined.spans[..2], first.spans[..]);
        for (index, span) in then.spans.iter().enumerate() {
            let mut moved = span.clone();
            for_each_tag(std::slice::from_mut(&mut moved), |tag| {
                tag.pass = tag.pass.map(|id| shift.pass(id).unwrap());
            });
            assert_eq!(joined.spans[shift.span(index).unwrap()], moved);
        }
        // A diagnostic may name a pass or span past those the path tags; one
        // that does not fit after the first path is refused, not wrapped.
        assert_eq!(shift.pass(u32::MAX - 5), Ok(u32::MAX));
        assert_eq!(shift.pass(u32::MAX - 4), Err(JoinError::PassIds));
        assert_eq!(shift.span(usize::MAX - 3), Ok(usize::MAX));
        assert_eq!(shift.span(usize::MAX - 2), Err(JoinError::Spans));
        assert_eq!(
            passes(&joined)[passes(&first).len()..],
            [Some(5), Some(6), None, Some(5), Some(6)]
        );
        // The crossing starts where the first path ends and climbs no higher
        // than the higher of its ends.
        let Span::Reposition { from, to, via, .. } = &joined.spans[2] else {
            panic!("{:?}", joined.spans[2]);
        };
        assert_eq!(Some(*from), first.end_pose());
        assert_eq!(Some(*to), then.start_pose());
        assert_eq!(
            *via,
            Clearance::Plane {
                point: Point3::new(2.0, 0.0, 5.0),
                normal: z
            }
        );
        assert_eq!(joined.tolerance.used(ToleranceStage::Contact), 0.02);

        // Where the second path starts where the first ends, nothing is
        // inserted and the shift is the first path's length.
        let touching = path(
            z,
            &[
                (Point3::new(2.0, 0.0, 5.0), None),
                (Point3::new(3.0, 0.0, 5.0), Some(0)),
            ],
            0.0,
        );
        let (joined, shift) = join(first.clone(), touching.clone(), []).unwrap();
        assert_eq!(
            shift,
            Shift {
                spans: 2,
                passes: 3,
                connector: None
            }
        );
        assert_eq!(joined.spans.len(), 4);
        assert!(
            !joined
                .spans
                .iter()
                .any(|span| matches!(span, Span::Reposition { .. }))
        );
        // A first path without pass IDs leaves the second's IDs alone.
        let untagged = path(z, &[(Point3::ZERO, None), (Point3::X, None)], 0.0);
        let (_, shift) = join(untagged, touching, []).unwrap();
        assert_eq!(shift.passes, 0);
    }

    #[test]
    fn a_crossing_between_leaned_axes_is_normal_to_their_mean() {
        // Axes leaned either way from Z by the same angle.
        let lean = |x: f64| Unit3::new(Vec3::new(x, 0.0, 2.0)).unwrap();
        let first = path(
            lean(1.0),
            &[
                (Point3::new(0.0, 0.0, 1.0), None),
                (Point3::new(1.0, 0.0, 1.0), Some(0)),
            ],
            0.0,
        );
        let then = path(
            lean(-1.0),
            &[
                (Point3::new(-3.0, 0.0, 2.0), None),
                (Point3::new(-4.0, 0.0, 2.0), Some(0)),
            ],
            0.0,
        );
        let (joined, shift) = join(first, then, []).unwrap();
        let Span::Reposition { via, .. } = &joined.spans[shift.connector.unwrap()] else {
            panic!("no crossing");
        };
        let Clearance::Plane { point, normal } = *via else {
            panic!("{via:?}");
        };
        assert!(normal.angle_to(&Unit3::Z) < 1e-12, "{normal:?}");
        assert_eq!(point, Point3::new(-3.0, 0.0, 2.0));
        // Opposite axes have no mean to cross along.
        let up = path(Unit3::Z, &[(Point3::ZERO, None), (Point3::X, None)], 0.0);
        let down = path(
            Unit3::new(Vec3::NEG_Z).unwrap(),
            &[(Point3::Y, None), (Point3::ONE, None)],
            0.0,
        );
        assert_eq!(join(up, down, []).unwrap_err(), JoinError::Transition);
    }

    #[test]
    fn only_paths_of_one_operation_and_tool_join() {
        let base = path(
            Unit3::Z,
            &[(Point3::ZERO, Some(0)), (Point3::X, Some(0))],
            0.0,
        );
        let mut other_op = base.clone();
        other_op.op = OpId("other".into());
        assert_eq!(
            join(base.clone(), other_op, []).unwrap_err(),
            JoinError::Operation
        );
        let mut other_tool = base.clone();
        other_tool.tool = ToolId("flat".into());
        assert_eq!(
            join(base.clone(), other_tool, []).unwrap_err(),
            JoinError::Tool
        );
        assert_eq!(
            join(base.clone(), base.clone(), [u32::MAX]).unwrap_err(),
            JoinError::PassIds
        );
        let high = path(
            Unit3::Z,
            &[(Point3::ZERO, None), (Point3::X, Some(u32::MAX))],
            0.0,
        );
        assert_eq!(join(base, high, []).unwrap_err(), JoinError::PassIds);
    }
}
