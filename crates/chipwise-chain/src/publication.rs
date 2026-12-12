//! Published toolpaths in job order, each kept with the limits it passed.

use std::{fmt, ops::Deref};

use chipwise_toolpath::{Span, Toolpath, ValidateOptions, ValidationError};

use crate::ValidatedToolpath;

/// Validated toolpaths in job order, each with the limits it passed under.
/// Reads as `&[Toolpath]`. Paths enter only as [`ValidatedToolpath`]s, so a
/// stored path is restored with [`ValidatedToolpath::restore`] under its
/// [`ValidatedPaths::options`]. The only edits are removing whole paths and
/// a checked boundary insertion.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ValidatedPaths {
    paths: Vec<Toolpath>,
    /// `options[i]` holds the limits `paths[i]` passed under.
    options: Vec<ValidateOptions>,
}

/// Where [`ValidatedPaths::insert_boundary`] put the boundary span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundaryInsertion {
    at: usize,
    /// Spans in the path before the insertion.
    before: usize,
}

/// Why [`ValidatedPaths::insert_boundary`] left the paths unchanged.
#[derive(Debug, Clone, PartialEq)]
pub enum BoundaryError {
    /// There is no path at `index`.
    MissingPath {
        /// Requested path index.
        index: usize,
        /// Number of paths.
        len: usize,
    },
    /// The path with the boundary fails its own limits. Error span indices
    /// count the boundary.
    Invalid(Vec<ValidationError>),
}

impl ValidatedPaths {
    /// Append a validated path with its limits.
    pub fn push(&mut self, path: ValidatedToolpath) {
        self.options.push(*path.options());
        self.paths.push(path.into_unvalidated());
    }

    /// The limits of each path, in path order.
    pub fn options(&self) -> &[ValidateOptions] {
        &self.options
    }

    /// Keep only the paths `keep` accepts, with their limits.
    pub fn retain(&mut self, mut keep: impl FnMut(&Toolpath, &ValidateOptions) -> bool) {
        // Decide first so a panicking `keep` leaves both lists untouched.
        let kept: Vec<bool> = self
            .paths
            .iter()
            .zip(&self.options)
            .map(|(path, options)| keep(path, options))
            .collect();
        let mut flags = kept.iter();
        self.paths.retain(|_| flags.next() == Some(&true));
        let mut flags = kept.iter();
        self.options.retain(|_| flags.next() == Some(&true));
    }

    /// Remove and return path `index`, shifting later paths down with their
    /// limits. Panics when there is no such path, as [`Vec::remove`] does.
    pub fn remove(&mut self, index: usize) -> Toolpath {
        self.options.remove(index);
        self.paths.remove(index)
    }

    /// Keep only the first `len` paths with their limits.
    pub fn truncate(&mut self, len: usize) {
        self.paths.truncate(len);
        self.options.truncate(len);
    }

    /// Insert `boundary` into path `index` after its leading events, so a
    /// spindle start and coolant there still come first, and validate the
    /// path again under its own limits. On error nothing changes.
    pub fn insert_boundary(
        &mut self,
        index: usize,
        boundary: Span,
    ) -> Result<BoundaryInsertion, BoundaryError> {
        let len = self.paths.len();
        let (Some(path), Some(options)) = (self.paths.get_mut(index), self.options.get(index))
        else {
            return Err(BoundaryError::MissingPath { index, len });
        };
        let before = path.spans.len();
        let at = path
            .spans
            .iter()
            .take_while(|span| matches!(span, Span::Event(_)))
            .count();
        path.spans.insert(at, boundary);
        match path.validate(options) {
            Ok(()) => Ok(BoundaryInsertion { at, before }),
            Err(errors) => {
                path.spans.remove(at);
                Err(BoundaryError::Invalid(errors))
            }
        }
    }
}

impl BoundaryInsertion {
    /// Index of the boundary span in the path.
    pub fn at(&self) -> usize {
        self.at
    }

    /// The span that was `span` before the insertion, or `None` when the
    /// path had no such span. Never returns the boundary.
    pub fn published_span(&self, span: usize) -> Option<usize> {
        (span < self.before).then(|| if span < self.at { span } else { span + 1 })
    }
}

impl Deref for ValidatedPaths {
    type Target = [Toolpath];

    fn deref(&self) -> &[Toolpath] {
        &self.paths
    }
}

impl AsRef<[Toolpath]> for ValidatedPaths {
    fn as_ref(&self) -> &[Toolpath] {
        &self.paths
    }
}

impl<'a> IntoIterator for &'a ValidatedPaths {
    type Item = &'a Toolpath;
    type IntoIter = std::slice::Iter<'a, Toolpath>;

    fn into_iter(self) -> Self::IntoIter {
        self.paths.iter()
    }
}

impl FromIterator<ValidatedToolpath> for ValidatedPaths {
    fn from_iter<I: IntoIterator<Item = ValidatedToolpath>>(paths: I) -> Self {
        let mut collected = Self::default();
        for path in paths {
            collected.push(path);
        }
        collected
    }
}

impl fmt::Display for BoundaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingPath { index, len } => {
                write!(f, "No toolpath {} of {len}.", index.saturating_add(1))
            }
            Self::Invalid(errors) => {
                for (i, error) in errors.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{error}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for BoundaryError {}

#[cfg(test)]
mod tests {
    use chipwise_geom::{
        Curve3, Point3, Unit3,
        tolerance::{ToleranceBudget, ToleranceStage},
    };
    use chipwise_toolpath::{
        Clearance, CoolantMode, Feed, MachineEvent, Move, MoveKind, MoveTag, OpId, Pose,
        RepositionReason, SpindleDirection, ToolId, ValidationCode,
    };

    use super::*;
    use crate::{OperationStart, finalize_operation};

    fn line(from: Point3, to: Point3) -> Move {
        Move {
            curve: Curve3::Line { from, to },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(500.0),
            tag: MoveTag::default(),
        }
    }

    fn cut(moves: Vec<Move>) -> Span {
        Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        }
    }

    fn comment(text: &str) -> Span {
        Span::Event(MachineEvent::Comment(text.into()))
    }

    fn tool_change() -> Span {
        Span::Event(MachineEvent::ToolChange {
            tool: ToolId("tool".into()),
            number: 3,
            length_register: 3,
        })
    }

    /// A unit square from the origin back to it, after `leading` spans.
    fn square(op: &str, leading: Vec<Span>) -> Toolpath {
        let corners = [Point3::ZERO, Point3::X, Point3::X + Point3::Y, Point3::Y];
        let moves = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&from, &to)| line(from, to))
            .collect();
        let mut spans = leading;
        spans.push(cut(moves));
        Toolpath {
            op: OpId(op.into()),
            tool: ToolId("tool".into()),
            spans,
            tolerance: Default::default(),
        }
    }

    /// Limits under which a 0.01 mm contact deviation passes.
    fn roughing() -> ValidateOptions {
        ValidateOptions {
            budget: ToleranceBudget::roughing(),
            ..ValidateOptions::default()
        }
    }

    /// Limits under which a 0.25 mm tip gap passes.
    fn loose() -> ValidateOptions {
        ValidateOptions {
            continuity: 0.5,
            ..ValidateOptions::default()
        }
    }

    /// A square that used 0.01 mm of contact tolerance: only roughing passes.
    fn rough(op: &str) -> Toolpath {
        let mut path = square(op, vec![comment(op)]);
        path.tolerance
            .record(ToleranceStage::Contact, 0.01)
            .unwrap();
        path
    }

    /// A square then a cut 0.25 mm from its end: only loose limits pass.
    fn gapped(op: &str) -> Toolpath {
        let mut path = square(op, vec![comment(op)]);
        let from = Point3::new(0.25, 0.0, 0.0);
        path.spans.push(cut(vec![line(from, from - Point3::Y)]));
        path
    }

    /// An orientation boundary from above the origin down to `to`.
    fn boundary(to: Point3, radius: f64) -> Span {
        let pose = |tip| Pose {
            tip,
            axis: Unit3::Z,
        };
        Span::Reposition {
            from: pose(Point3::new(0.0, 0.0, 10.0)),
            to: pose(to),
            via: Clearance::Sphere {
                center: Point3::ZERO,
                radius,
            },
            reason: RepositionReason::OrientationChange,
        }
    }

    fn valid(path: Toolpath, options: &ValidateOptions) -> ValidatedToolpath {
        ValidatedToolpath::restore(path, options).unwrap()
    }

    /// Square, rough and gapped paths, each under the limits it needs.
    fn three() -> ValidatedPaths {
        [
            valid(square("a", vec![comment("a")]), &ValidateOptions::default()),
            valid(rough("b"), &roughing()),
            valid(gapped("c"), &loose()),
        ]
        .into_iter()
        .collect()
    }

    fn ops(paths: &ValidatedPaths) -> Vec<&str> {
        paths.into_iter().map(|path| path.op.0.as_str()).collect()
    }

    fn codes(errors: &[ValidationError]) -> Vec<(ValidationCode, Option<usize>)> {
        errors
            .iter()
            .map(|error| (error.code, error.span))
            .collect()
    }

    fn invalid(error: BoundaryError) -> Vec<(ValidationCode, Option<usize>)> {
        match error {
            BoundaryError::Invalid(errors) => codes(&errors),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_path_keeps_its_own_limits_through_removal_and_later_boundaries() {
        // The rough and gapped paths fail the default limits on their own.
        let default = ValidateOptions::default();
        assert!(rough("b").validate(&default).is_err());
        assert!(gapped("c").validate(&default).is_err());

        let mut paths = three();
        let view: &[Toolpath] = &paths;
        assert_eq!(
            view,
            [square("a", vec![comment("a")]), rough("b"), gapped("c")]
        );
        assert_eq!(paths.options(), [default, roughing(), loose()]);

        // Removing the middle path moves the gapped path's limits with it.
        paths.retain(|path, _| path.op.0 != "b");
        assert_eq!(ops(&paths), ["a", "c"]);
        assert_eq!(paths.options(), [default, loose()]);

        // A boundary landing 0.25 mm short of the first cut passes only under
        // the gapped path's own limits, now at index 1.
        let short = boundary(Point3::new(-0.25, 0.0, 0.0), 20.0);
        let before = paths.clone();
        assert_eq!(
            invalid(paths.insert_boundary(0, short.clone()).unwrap_err()),
            [(ValidationCode::SpanTipDiscontinuity, Some(2))]
        );
        assert_eq!(paths, before);
        let insertion = paths.insert_boundary(1, short.clone()).unwrap();
        assert_eq!(insertion.at(), 1);
        assert_eq!(paths[1].spans[1], short);
        assert!(paths[1].validate(&default).is_err());
        assert_eq!(paths[1].validate(&loose()), Ok(()));
        assert_eq!(paths.options(), [default, loose()]);

        // The rough path takes a boundary under roughing and keeps it after
        // the paths ahead of it are removed.
        let mut paths = three();
        paths.retain(|path, options| path.op.0 != "a" && *options != loose());
        assert_eq!(ops(&paths), ["b"]);
        paths
            .insert_boundary(0, boundary(Point3::ZERO, 20.0))
            .unwrap();
        assert!(paths[0].validate(&default).is_err());
        assert_eq!(paths.options(), [roughing()]);

        // Removing every path leaves nothing to insert into.
        paths.retain(|_, _| false);
        assert!(paths.is_empty() && paths.options().is_empty());
        assert_eq!(paths, ValidatedPaths::default());
    }

    #[test]
    fn removing_a_whole_path_takes_its_limits_and_keeps_the_rest_paired() {
        let default = ValidateOptions::default();
        let mut paths = three();
        assert_eq!(paths.remove(1), rough("b"));
        assert_eq!(ops(&paths), ["a", "c"]);
        assert_eq!(paths.options(), [default, loose()]);
        // The gapped path, now first, still takes a boundary only under its
        // own limits.
        let short = boundary(Point3::new(-0.25, 0.0, 0.0), 20.0);
        assert_eq!(paths.insert_boundary(1, short).unwrap().at(), 1);

        let mut paths = three();
        paths.truncate(5);
        assert_eq!(paths, three());
        paths.truncate(1);
        assert_eq!(ops(&paths), ["a"]);
        assert_eq!(paths.options(), [default]);
        paths.truncate(0);
        assert_eq!(paths, ValidatedPaths::default());

        // A missing index panics before either list changes.
        let mut paths = three();
        let missing = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| paths.remove(3)));
        assert!(missing.is_err());
        assert_eq!(paths, three());
    }

    #[test]
    fn a_preview_subset_carries_the_limits_of_the_paths_it_keeps() {
        let paths = three();
        for keep in [vec!["c"], vec!["a", "c"], vec!["b", "a"], vec![]] {
            let mut preview = paths.clone();
            preview.retain(|path, _| keep.contains(&path.op.0.as_str()));
            let expected: Vec<_> = paths
                .iter()
                .zip(paths.options())
                .filter(|(path, _)| keep.contains(&path.op.0.as_str()))
                .collect();
            assert_eq!(preview.len(), expected.len());
            for ((path, options), (want, want_options)) in
                preview.iter().zip(preview.options()).zip(expected)
            {
                assert_eq!((path, options), (want, want_options));
                assert_eq!(path.validate(options), Ok(()));
            }
        }
        assert_eq!(paths, three());
    }

    #[test]
    fn the_boundary_follows_any_run_of_leading_events_with_every_span_mapped() {
        let default = ValidateOptions::default();
        let start = OperationStart {
            rpm: 9_000.0,
            direction: SpindleDirection::Cw,
            coolant: Some(CoolantMode::Flood),
        };
        let started = |leading| finalize_operation(square("s", leading), Some(start), &default);
        let mut later = square("l", vec![comment("l")]);
        later.spans.extend([
            Span::Event(MachineEvent::Stop { optional: true }),
            comment("after"),
        ]);
        let cases = [
            // No leading event: the boundary goes first.
            (valid(square("m", Vec::new()), &default), 0),
            (valid(square("c", vec![comment("c")]), &default), 1),
            // Change, spindle, coolant, then the comment after the change.
            (started(vec![tool_change(), comment("probe")]).unwrap(), 4),
            (started(Vec::new()).unwrap(), 2),
            // Events after the motion stay after it.
            (valid(later, &default), 1),
        ];
        let to = Point3::ZERO;
        for (path, at) in cases {
            let input = (*path).clone();
            let mut paths: ValidatedPaths = [path].into_iter().collect();
            let insertion = paths.insert_boundary(0, boundary(to, 20.0)).unwrap();
            let mut expected = input.spans.clone();
            expected.insert(at, boundary(to, 20.0));
            assert_eq!(paths[0].spans, expected, "{}", input.op.0);
            assert_eq!(insertion.at(), at);
            for (i, span) in input.spans.iter().enumerate() {
                let published = insertion.published_span(i).unwrap();
                assert_eq!(published, if i < at { i } else { i + 1 });
                assert_eq!(&paths[0].spans[published], span);
            }
            let len = input.spans.len();
            for missing in [len, len + 1, usize::MAX] {
                assert_eq!(insertion.published_span(missing), None);
            }
        }

        // A path of events alone takes the boundary at its end.
        let events = Toolpath {
            spans: vec![comment("only"), tool_change()],
            ..square("e", Vec::new())
        };
        let mut paths: ValidatedPaths = [valid(events, &default)].into_iter().collect();
        let insertion = paths.insert_boundary(0, boundary(to, 20.0)).unwrap();
        assert_eq!(insertion.at(), 2);
        assert_eq!(
            (0..3)
                .map(|i| insertion.published_span(i))
                .collect::<Vec<_>>(),
            [Some(0), Some(1), None]
        );
    }

    #[test]
    fn a_refused_boundary_leaves_every_path_and_limit_unchanged() {
        let mut paths = three();
        let before = paths.clone();
        for index in [3, 4, usize::MAX] {
            assert_eq!(
                paths.insert_boundary(index, boundary(Point3::ZERO, 20.0)),
                Err(BoundaryError::MissingPath { index, len: 3 })
            );
        }
        // A bad clearance is reported at the boundary, a gap past the
        // gapped path's 0.5 mm limit at the span after it.
        assert_eq!(
            invalid(
                paths
                    .insert_boundary(1, boundary(Point3::ZERO, -1.0))
                    .unwrap_err()
            ),
            [(ValidationCode::InvalidClearanceRadius, Some(1))]
        );
        assert_eq!(
            invalid(
                paths
                    .insert_boundary(2, boundary(Point3::new(-1.0, 0.0, 0.0), 20.0))
                    .unwrap_err()
            ),
            [(ValidationCode::SpanTipDiscontinuity, Some(2))]
        );
        assert_eq!(paths, before);
        let error = paths
            .insert_boundary(0, boundary(Point3::ZERO, -1.0))
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Span 2: Clearance radius must be positive in mm."
        );
        assert_eq!(
            ValidatedPaths::default().insert_boundary(0, comment("x")),
            Err(BoundaryError::MissingPath { index: 0, len: 0 })
        );
    }

    #[test]
    fn a_restore_checks_its_explicit_limits_and_never_adds_a_second_startup() {
        let start = OperationStart {
            rpm: 12_000.0,
            direction: SpindleDirection::Ccw,
            coolant: Some(CoolantMode::Mist),
        };
        let mut paths = three();
        let started = finalize_operation(rough("s"), Some(start), &roughing()).unwrap();
        assert_eq!(started.options(), &roughing());
        paths.push(started);
        paths
            .insert_boundary(3, boundary(Point3::ZERO, 20.0))
            .unwrap();

        // The wire form is each path with its limits.
        let wire: Vec<(Toolpath, ValidateOptions)> = paths
            .iter()
            .cloned()
            .zip(paths.options().iter().copied())
            .collect();
        let restored = wire
            .iter()
            .map(|(path, options)| ValidatedToolpath::restore(path.clone(), options))
            .collect::<Result<ValidatedPaths, _>>()
            .unwrap();
        assert_eq!(restored, paths);
        let spindles = restored[3]
            .spans
            .iter()
            .filter(|span| matches!(span, Span::Event(MachineEvent::Spindle { .. })))
            .count();
        assert_eq!(spindles, 1);
        let single = ValidatedToolpath::restore(wire[3].0.clone(), &wire[3].1).unwrap();
        assert_eq!(*single, wire[3].0);
        for i in 0..wire[3].0.spans.len() {
            assert_eq!(single.published_span(i), Some(i));
        }

        // Limits other than the path's own are checked, not trusted.
        let default = ValidateOptions::default();
        let refused = |path: &Toolpath, options| {
            codes(&ValidatedToolpath::restore(path.clone(), &options).unwrap_err())
        };
        assert_eq!(
            refused(&wire[1].0, default),
            [(ValidationCode::ToleranceExceeded, None)]
        );
        assert_eq!(
            refused(&wire[2].0, default),
            [(ValidationCode::SpanTipDiscontinuity, Some(2))]
        );
        let square = &wire[0].0;
        for (options, code) in [
            (
                ValidateOptions {
                    continuity: f64::NAN,
                    ..default
                },
                ValidationCode::NonFinite,
            ),
            (
                ValidateOptions {
                    axis_continuity: f64::INFINITY,
                    ..default
                },
                ValidationCode::NonFinite,
            ),
            (
                ValidateOptions {
                    axis_lever: -1.0,
                    ..default
                },
                ValidationCode::InvalidOption,
            ),
        ] {
            assert_eq!(refused(square, options), [(code, None)]);
        }

        // A transformed path is checked again under the same limits.
        let mut edited = restored[2].clone();
        edited.spans.push(comment("end"));
        assert!(ValidatedToolpath::restore(edited, &loose()).is_ok());
        let mut edited = restored[2].clone();
        let Span::ConstantAxis { moves, .. } = &mut edited.spans[2] else {
            unreachable!()
        };
        moves[0].feed = Feed::PerMinute(0.0);
        assert_eq!(
            refused(&edited, loose()),
            [(ValidationCode::InvalidFeed, Some(2))]
        );
    }
}
