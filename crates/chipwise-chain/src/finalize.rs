//! One operation's startup events and its single structural validation.

use std::ops::Deref;

use chipwise_toolpath::{
    CoolantMode, MachineEvent, Span, SpindleDirection, Toolpath, ValidateOptions, ValidationCode,
    ValidationError,
};

/// Spindle start and optional coolant that open an operation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OperationStart {
    /// Spindle speed in rev/min. Validation requires it finite and positive.
    pub rpm: f64,
    /// Spindle rotation direction.
    pub direction: SpindleDirection,
    /// Coolant selected after the spindle starts, if any.
    pub coolant: Option<CoolantMode>,
}

/// A canonical toolpath that passed structural validation with its startup
/// events inserted, and the limits it passed under. It cannot be mutated or
/// deserialized; take it apart with [`ValidatedToolpath::into_unvalidated`]
/// to change it, and check it again with [`ValidatedToolpath::restore`].
#[derive(Debug, Clone)]
pub struct ValidatedToolpath {
    path: Toolpath,
    options: ValidateOptions,
    /// Published index of the first startup span.
    startup_at: usize,
    /// Number of startup spans, zero without a startup.
    startup_count: usize,
}

impl ValidatedToolpath {
    /// Validate an already published path, startup included, under `options`.
    /// Nothing is inserted, so input and published spans are the same.
    pub fn restore(
        path: Toolpath,
        options: &ValidateOptions,
    ) -> Result<Self, Vec<ValidationError>> {
        path.validate(options)?;
        Ok(Self {
            path,
            options: *options,
            startup_at: 0,
            startup_count: 0,
        })
    }

    /// The limits the path passed under.
    pub fn options(&self) -> &ValidateOptions {
        &self.options
    }

    /// The published span holding input span `input_span`, or `None` when
    /// the input had no such span. Input spans before the startup keep their
    /// index and later ones shift past it. Never returns a startup span.
    pub fn published_span(&self, input_span: usize) -> Option<usize> {
        let input_len = self.path.spans.len() - self.startup_count;
        (input_span < input_len).then(|| {
            if input_span < self.startup_at {
                input_span
            } else {
                input_span + self.startup_count
            }
        })
    }

    /// The path, startup events included, without the validation guarantee.
    pub fn into_unvalidated(self) -> Toolpath {
        self.path
    }
}

impl Deref for ValidatedToolpath {
    type Target = Toolpath;

    fn deref(&self) -> &Toolpath {
        &self.path
    }
}

impl AsRef<Toolpath> for ValidatedToolpath {
    fn as_ref(&self) -> &Toolpath {
        &self.path
    }
}

/// Insert the spindle start, then any coolant, after the last tool change
/// among the input's leading events (or ahead of every span when there is
/// none) and validate the result once. A tool change stops the spindle, so a
/// startup before it would not hold. This is a structural check only, not a
/// clearance check.
///
/// Input spans keep their order. Nothing after the first non-event span
/// moves relative to the input, so a later tool change, spindle or coolant
/// event still takes effect. Error span indices refer to the published path;
/// use [`ValidatedToolpath::published_span`] to map input indices. Events
/// carry no pose, so the startup changes no other diagnostic. An input with
/// no spans is still refused even though the startup would give the path
/// spans.
pub fn finalize_operation(
    mut path: Toolpath,
    start: Option<OperationStart>,
    options: &ValidateOptions,
) -> Result<ValidatedToolpath, Vec<ValidationError>> {
    let empty = path.spans.is_empty();
    let startup_at = path
        .spans
        .iter()
        .take_while(|span| matches!(span, Span::Event(_)))
        .enumerate()
        .filter(|(_, span)| matches!(span, Span::Event(MachineEvent::ToolChange { .. })))
        .last()
        .map_or(0, |(i, _)| i + 1);
    let startup_count = match start {
        Some(start) => {
            let spindle = Span::Event(MachineEvent::Spindle {
                rpm: start.rpm,
                direction: start.direction,
            });
            let coolant = start
                .coolant
                .map(|mode| Span::Event(MachineEvent::Coolant(mode)));
            let count = 1 + usize::from(coolant.is_some());
            path.spans.splice(
                startup_at..startup_at,
                std::iter::once(spindle).chain(coolant),
            );
            count
        }
        None => 0,
    };
    let mut errors = path.validate(options).err().unwrap_or_default();
    // Without a startup validation already reported the empty input.
    if empty && startup_count > 0 {
        errors.insert(
            0,
            ValidationError {
                code: ValidationCode::EmptySpans,
                span: None,
                item: None,
                location: None,
                message: "The operation has no spans.".into(),
            },
        );
    }
    if errors.is_empty() {
        Ok(ValidatedToolpath {
            path,
            options: *options,
            startup_at,
            startup_count,
        })
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use chipwise_geom::{Curve3, Point3, Unit3};
    use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, ToolId};

    use super::*;

    fn line(from: Point3, to: Point3, feed: Feed) -> Move {
        Move {
            curve: Curve3::Line { from, to },
            kind: MoveKind::Cut,
            feed,
            tag: MoveTag::default(),
        }
    }

    fn path(spans: Vec<Span>) -> Toolpath {
        Toolpath {
            op: OpId("op".into()),
            tool: ToolId("tool".into()),
            spans,
            tolerance: Default::default(),
        }
    }

    fn cut(moves: Vec<Move>) -> Span {
        Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        }
    }

    fn square() -> Toolpath {
        let corners = [Point3::ZERO, Point3::X, Point3::X + Point3::Y, Point3::Y];
        let moves = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&from, &to)| line(from, to, Feed::PerMinute(500.0)))
            .collect();
        path(vec![
            Span::Event(MachineEvent::Comment("pocket".into())),
            cut(moves),
        ])
    }

    fn start(rpm: f64, coolant: Option<CoolantMode>) -> OperationStart {
        OperationStart {
            rpm,
            direction: SpindleDirection::Ccw,
            coolant,
        }
    }

    fn starts() -> [Option<OperationStart>; 3] {
        [
            None,
            Some(start(12_000.0, None)),
            Some(start(12_000.0, Some(CoolantMode::Mist))),
        ]
    }

    fn codes(errors: &[ValidationError]) -> Vec<(ValidationCode, Option<usize>)> {
        errors
            .iter()
            .map(|error| (error.code, error.span))
            .collect()
    }

    fn tool_change(tool: &str) -> Span {
        Span::Event(MachineEvent::ToolChange {
            tool: ToolId(tool.into()),
            number: 3,
            length_register: 3,
        })
    }

    fn comment(text: &str) -> Span {
        Span::Event(MachineEvent::Comment(text.into()))
    }

    fn spindle(rpm: f64) -> Span {
        Span::Event(MachineEvent::Spindle {
            rpm,
            direction: SpindleDirection::Ccw,
        })
    }

    /// The square's spans after `leading` events, then `trailing` spans.
    fn around_square(leading: Vec<Span>, trailing: Vec<Span>) -> Toolpath {
        let mut input = square();
        input.spans.splice(..0, leading);
        input.spans.extend(trailing);
        input
    }

    /// Checks the published path is the input with exactly `startup` spliced
    /// in at `at`, and that `published_span` agrees for every input index and
    /// refuses indices the input does not have.
    fn assert_inserted(
        finalized: &ValidatedToolpath,
        input: &Toolpath,
        at: usize,
        startup: &[Span],
    ) {
        let mut expected = input.spans.clone();
        expected.splice(at..at, startup.iter().cloned());
        assert_eq!(finalized.spans, expected);
        assert_eq!(
            (finalized.startup_at, finalized.startup_count),
            (at, startup.len())
        );
        for i in 0..input.spans.len() {
            let published = if i < at { i } else { i + startup.len() };
            assert_eq!(
                finalized.published_span(i),
                Some(published),
                "input span {i}"
            );
        }
        let len = input.spans.len();
        for missing in [len, len + 1, usize::MAX - startup.len(), usize::MAX] {
            assert_eq!(
                finalized.published_span(missing),
                None,
                "input span {missing}"
            );
        }
    }

    #[test]
    fn startup_precedes_every_input_span_with_coolant_after_the_spindle() {
        let input = square();
        let opts = ValidateOptions::default();
        let bare = finalize_operation(input.clone(), None, &opts).unwrap();
        assert_eq!(bare.startup_count, 0);
        assert_eq!(*bare, input);

        let spindle = spindle(12_000.0);
        let only = finalize_operation(input.clone(), Some(start(12_000.0, None)), &opts).unwrap();
        assert_eq!(only.startup_count, 1);
        assert_eq!(only.spans[0], spindle);

        let both = finalize_operation(
            input.clone(),
            Some(start(12_000.0, Some(CoolantMode::Flood))),
            &opts,
        )
        .unwrap();
        assert_eq!(both.startup_count, 2);
        assert_eq!(
            both.spans[..2],
            [
                spindle,
                Span::Event(MachineEvent::Coolant(CoolantMode::Flood))
            ]
        );
        // The input's own leading event follows the startup unchanged.
        assert_eq!(both.spans[2..], input.spans[..]);
        assert_eq!((both.op.clone(), both.tool.clone()), (input.op, input.tool));
        assert_eq!(
            both.as_ref().spans.len(),
            both.clone().into_unvalidated().spans.len()
        );
    }

    #[test]
    fn without_a_leading_tool_change_input_span_i_shifts_by_the_startup_count() {
        let mut input = square();
        input
            .spans
            .push(Span::Event(MachineEvent::Stop { optional: true }));
        input.spans.push(cut(vec![line(
            Point3::ZERO,
            -Point3::Y,
            Feed::PerMinute(200.0),
        )]));
        for start in starts() {
            let finalized =
                finalize_operation(input.clone(), start, &ValidateOptions::default()).unwrap();
            let count = finalized.startup_count;
            assert_eq!(finalized.spans.len(), input.spans.len() + count);
            for (i, span) in input.spans.iter().enumerate() {
                assert_eq!(finalized.published_span(i), Some(i + count));
                assert_eq!(&finalized.spans[i + count], span);
            }
        }
    }

    #[test]
    fn published_span_maps_a_one_span_input_and_refuses_missing_indices() {
        // The smallest input: its only span is motion, so the startup goes first.
        let single = path(vec![cut(vec![line(
            Point3::ZERO,
            Point3::X,
            Feed::PerMinute(300.0),
        )])]);
        let opts = ValidateOptions::default();
        let bare = finalize_operation(single.clone(), None, &opts).unwrap();
        assert_inserted(&bare, &single, 0, &[]);
        let finalized =
            finalize_operation(single.clone(), Some(start(8_000.0, None)), &opts).unwrap();
        assert_inserted(&finalized, &single, 0, &[spindle(8_000.0)]);
    }

    #[test]
    fn startup_follows_the_last_of_several_leading_tool_changes_among_comments() {
        // A tool change clears the spindle in replay, so the startup must come
        // after the last one before motion. Comments around and between them
        // keep their places, including the one after the last change.
        let input = around_square(
            vec![
                comment("setup"),
                tool_change("tool"),
                comment("probe"),
                tool_change("tool"),
            ],
            Vec::new(),
        );
        // The square's own leading comment sits between the last change and
        // the first motion, so the startup goes before it at index 4.
        let opts = ValidateOptions::default();
        let startup = [
            spindle(12_000.0),
            Span::Event(MachineEvent::Coolant(CoolantMode::Mist)),
        ];
        let mist = start(12_000.0, Some(CoolantMode::Mist));
        let finalized = finalize_operation(input.clone(), Some(mist), &opts).unwrap();
        assert_inserted(&finalized, &input, 4, &startup);
        // A tool change as the very first span, with no comments: index 1.
        let bare = around_square(vec![tool_change("tool")], Vec::new());
        let finalized =
            finalize_operation(bare.clone(), Some(start(12_000.0, None)), &opts).unwrap();
        assert_inserted(&finalized, &bare, 1, &startup[..1]);
    }

    #[test]
    fn a_tool_change_after_motion_begins_does_not_move_the_startup() {
        // The second square starts where the first ends, at the origin.
        let later = square().spans;
        let opts = ValidateOptions::default();
        let startup = [spindle(9_000.0)];
        // No leading change: the startup goes first; the later change stays put.
        let input = around_square(
            Vec::new(),
            [vec![tool_change("tool")], later.clone()].concat(),
        );
        let finalized =
            finalize_operation(input.clone(), Some(start(9_000.0, None)), &opts).unwrap();
        assert_inserted(&finalized, &input, 0, &startup);
        // A leading change and a later one: only the leading one counts.
        let input = around_square(
            vec![tool_change("tool")],
            [vec![tool_change("tool")], later].concat(),
        );
        let finalized =
            finalize_operation(input.clone(), Some(start(9_000.0, None)), &opts).unwrap();
        assert_inserted(&finalized, &input, 1, &startup);
    }

    #[test]
    fn without_a_start_tool_changes_leave_the_path_and_mapping_unchanged() {
        let input = around_square(
            vec![comment("setup"), tool_change("tool")],
            vec![tool_change("tool")],
        );
        let finalized =
            finalize_operation(input.clone(), None, &ValidateOptions::default()).unwrap();
        assert_eq!(*finalized, input);
        assert_inserted(&finalized, &input, 2, &[]);
    }

    #[test]
    fn startup_keeps_leading_and_trailing_coolant_and_spindle_events_in_order() {
        // Coolant off and a spindle stop before the change, a cooldown after
        // the motion: the startup lands between the change and the comment,
        // and nothing else moves relative to the input.
        let off = Span::Event(MachineEvent::Coolant(CoolantMode::Off));
        let stop = Span::Event(MachineEvent::SpindleStop);
        let input = around_square(
            vec![off.clone(), stop.clone(), tool_change("tool")],
            vec![off.clone(), stop.clone()],
        );
        let startup = [
            spindle(6_000.0),
            Span::Event(MachineEvent::Coolant(CoolantMode::Flood)),
        ];
        let finalized = finalize_operation(
            input.clone(),
            Some(start(6_000.0, Some(CoolantMode::Flood))),
            &ValidateOptions::default(),
        )
        .unwrap();
        assert_inserted(&finalized, &input, 3, &startup);
        // Published: off, stop, change, spindle, flood, comment, cut, off, stop.
        assert_eq!(finalized.published_span(2), Some(2));
        assert_eq!(finalized.published_span(3), Some(5));
        assert_eq!(finalized.published_span(6), Some(8));
        assert_eq!(finalized.published_span(7), None);
        assert_eq!(finalized.spans[7..], [off, stop]);
    }

    #[test]
    fn validation_reports_each_error_at_its_published_index_around_the_startup() {
        // A mismatched leading change keeps its index, the bad startup is
        // reported where it was inserted, and the bad feed after it shifts.
        let mut input = around_square(vec![tool_change("other"), tool_change("tool")], Vec::new());
        let Span::ConstantAxis { moves, .. } = &mut input.spans[3] else {
            unreachable!()
        };
        moves[0].feed = Feed::PerMinute(0.0);
        let opts = ValidateOptions::default();
        let start = start(-1.0, Some(CoolantMode::Air));
        let errors = finalize_operation(input.clone(), Some(start), &opts).unwrap_err();
        let mut found = codes(&errors);
        found.sort_by_key(|&(_, span)| span);
        assert_eq!(
            found,
            [
                (ValidationCode::ToolChangeMismatch, Some(0)),
                (ValidationCode::InvalidSpindleRpm, Some(2)),
                (ValidationCode::InvalidFeed, Some(5)),
            ]
        );
        // The same errors as validating the hand-built published path.
        let mut published = input;
        published.spans.splice(
            2..2,
            [
                spindle(-1.0),
                Span::Event(MachineEvent::Coolant(CoolantMode::Air)),
            ],
        );
        assert_eq!(Err(errors), published.validate(&opts));
    }

    #[test]
    fn invalid_existing_motion_and_feed_are_reported_at_shifted_spans() {
        let opts = ValidateOptions::default();
        let mut feed = square();
        let Span::ConstantAxis { moves, .. } = &mut feed.spans[1] else {
            unreachable!()
        };
        moves[2].feed = Feed::PerMinute(0.0);
        let mut motion = square();
        let Span::ConstantAxis { moves, .. } = &mut motion.spans[1] else {
            unreachable!()
        };
        moves[3].curve = Curve3::Line {
            from: Point3::new(0.0, 2.0, 0.0),
            to: Point3::ZERO,
        };
        // A second span that starts away from the first one's end.
        let mut gap = square();
        gap.spans.push(cut(vec![line(
            Point3::X,
            Point3::new(2.0, 0.0, 0.0),
            Feed::PerMinute(500.0),
        )]));
        for (input, expected) in [
            (feed, (ValidationCode::InvalidFeed, 1)),
            (motion, (ValidationCode::MoveDiscontinuity, 1)),
            (gap, (ValidationCode::SpanTipDiscontinuity, 2)),
        ] {
            for start in starts() {
                let errors = finalize_operation(input.clone(), start, &opts).unwrap_err();
                let count = start.map_or(0, |start| 1 + usize::from(start.coolant.is_some()));
                assert_eq!(
                    codes(&errors),
                    [(expected.0, Some(expected.1 + count))],
                    "{start:?}"
                );
            }
        }
    }

    #[test]
    fn spindle_speed_is_refused_exactly_where_toolpath_validation_refuses_it() {
        let opts = ValidateOptions::default();
        for (rpm, code) in [
            (f64::MIN_POSITIVE, None),
            (1.0, None),
            (f64::MAX, None),
            (0.0, Some(ValidationCode::InvalidSpindleRpm)),
            (-0.0, Some(ValidationCode::InvalidSpindleRpm)),
            (-1.0, Some(ValidationCode::InvalidSpindleRpm)),
            (f64::NAN, Some(ValidationCode::NonFinite)),
            (f64::INFINITY, Some(ValidationCode::NonFinite)),
            (f64::NEG_INFINITY, Some(ValidationCode::NonFinite)),
        ] {
            let start = start(rpm, Some(CoolantMode::Air));
            let result = finalize_operation(square(), Some(start), &opts);
            let mut published = square();
            published.spans.splice(
                ..0,
                [
                    Span::Event(MachineEvent::Spindle {
                        rpm,
                        direction: start.direction,
                    }),
                    Span::Event(MachineEvent::Coolant(CoolantMode::Air)),
                ],
            );
            let direct = published.validate(&opts);
            match code {
                None => {
                    assert_eq!(direct, Ok(()));
                    assert_eq!(result.unwrap().startup_count, 2);
                }
                Some(code) => {
                    let errors = result.unwrap_err();
                    assert_eq!(codes(&errors), [(code, Some(0))], "{rpm}");
                    assert_eq!(Err(errors), direct);
                }
            }
        }
    }

    #[test]
    fn a_startup_never_conceals_an_empty_input() {
        let opts = ValidateOptions::default();
        for start in starts() {
            let errors = finalize_operation(path(Vec::new()), start, &opts).unwrap_err();
            assert_eq!(codes(&errors), [(ValidationCode::EmptySpans, None)]);
        }
        // Both problems are reported when the startup is also invalid.
        let errors =
            finalize_operation(path(Vec::new()), Some(start(-5.0, None)), &opts).unwrap_err();
        assert_eq!(
            codes(&errors),
            [
                (ValidationCode::EmptySpans, None),
                (ValidationCode::InvalidSpindleRpm, Some(0)),
            ]
        );
        // An input of events alone is not empty to validation, and the
        // startup does not change that answer either way.
        let events = path(vec![Span::Event(MachineEvent::Comment("note".into()))]);
        assert_eq!(events.validate(&opts), Ok(()));
        for start in starts() {
            assert!(finalize_operation(events.clone(), start, &opts).is_ok());
        }
    }
}
