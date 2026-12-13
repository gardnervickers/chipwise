//! A setup's published toolpaths on the wire. `toolpaths` holds the paths
//! exactly as they read, and `toolpath_limits` the limits each one passed,
//! in the same order. Reading them back validates every path again under
//! its own limits; a missing, extra or invalid entry refuses the whole
//! program, so nothing restored is re-defaulted or trusted unchecked.

use chipwise_chain::{ValidatedPaths, ValidatedToolpath};
use chipwise_toolpath::{Toolpath, ValidateOptions};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

#[derive(Serialize)]
struct Written<'a> {
    toolpaths: &'a [Toolpath],
    toolpath_limits: &'a [ValidateOptions],
}

#[derive(Deserialize)]
struct Read {
    toolpaths: Vec<Toolpath>,
    toolpath_limits: Vec<ValidateOptions>,
}

pub(crate) fn serialize<S: Serializer>(
    paths: &ValidatedPaths,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    Written {
        toolpaths: paths,
        toolpath_limits: paths.options(),
    }
    .serialize(serializer)
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<ValidatedPaths, D::Error> {
    let Read {
        toolpaths,
        toolpath_limits,
    } = Read::deserialize(deserializer)?;
    if toolpaths.len() != toolpath_limits.len() {
        return Err(D::Error::custom(format!(
            "{} toolpaths with limits for {}",
            toolpaths.len(),
            toolpath_limits.len()
        )));
    }
    toolpaths
        .into_iter()
        .zip(toolpath_limits)
        .enumerate()
        .map(|(index, (path, options))| {
            let op = path.op.0.clone();
            ValidatedToolpath::restore(path, &options).map_err(|errors| {
                let errors: Vec<_> = errors.iter().map(ToString::to_string).collect();
                D::Error::custom(format!(
                    "Toolpath {} ({op}) fails its limits: {}",
                    index + 1,
                    errors.join(" ")
                ))
            })
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use chipwise_geom::{
        Curve3, Point3, Unit3,
        tolerance::{ToleranceBudget, ToleranceStage},
    };
    use chipwise_toolpath::{Feed, MachineEvent, Move, MoveKind, OpId, Span, ToolId};
    use serde_json::{Value, json};

    use crate::SetupProgram;

    use super::*;

    fn cut(from: Point3, to: Point3) -> Span {
        Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::Line { from, to },
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(400.0),
                tag: Default::default(),
            }],
        }
    }

    pub(crate) fn path(op: &str, spans: Vec<Span>) -> Toolpath {
        Toolpath {
            op: OpId(op.into()),
            tool: ToolId("t".into()),
            spans,
            tolerance: Default::default(),
        }
    }

    /// A path that passes only roughing limits, one that passes only a
    /// 0.5 mm continuity, and one of events alone that passes any.
    fn published() -> (ValidatedPaths, [ValidateOptions; 3]) {
        let roughing = ValidateOptions {
            budget: ToleranceBudget::roughing(),
            ..ValidateOptions::default()
        };
        let loose = ValidateOptions {
            continuity: 0.5,
            axis_lever: 40.0,
            ..ValidateOptions::default()
        };
        let events = ValidateOptions {
            axis_continuity: 1e-6,
            ..ValidateOptions::default()
        };
        let mut rough = path("rough", vec![cut(Point3::ZERO, Point3::X)]);
        rough
            .tolerance
            .record(ToleranceStage::Contact, 0.01)
            .unwrap();
        let gapped = path(
            "gapped",
            vec![
                cut(Point3::ZERO, Point3::X),
                cut(Point3::new(1.25, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)),
            ],
        );
        let note = path(
            "note",
            vec![Span::Event(MachineEvent::Comment("note".into()))],
        );
        for (path, options) in [(&rough, &roughing), (&gapped, &loose)] {
            assert!(path.validate(&ValidateOptions::default()).is_err());
            assert_eq!(path.validate(options), Ok(()));
        }
        let limits = [roughing, loose, events];
        let paths = [rough, gapped, note]
            .into_iter()
            .zip(&limits)
            .map(|(path, options)| ValidatedToolpath::restore(path, options).unwrap())
            .collect();
        (paths, limits)
    }

    /// The one way tests build a program: from paths already validated,
    /// never from hand-written wire fields.
    pub(crate) fn program(toolpaths: ValidatedPaths) -> SetupProgram {
        SetupProgram {
            setup: "top".into(),
            work_offset: "G54".into(),
            toolpaths,
            allowances: Default::default(),
            authorized_removal: Default::default(),
            omitted: Default::default(),
            rotary_indexes: Default::default(),
            incoming_stock: Default::default(),
            stock_before: Default::default(),
            entry_stock: None,
        }
    }

    fn restore(wire: &Value) -> Result<SetupProgram, String> {
        serde_json::from_value(wire.clone()).map_err(|error| error.to_string())
    }

    #[test]
    fn a_program_restores_each_path_under_exactly_the_limits_it_passed() {
        let (paths, limits) = published();
        let wire = serde_json::to_value(program(paths.clone())).unwrap();
        // The paths read as they always have, the limits beside them.
        assert_eq!(wire["toolpaths"], serde_json::to_value(&paths[..]).unwrap());
        assert_eq!(
            wire["toolpath_limits"],
            serde_json::to_value(limits).unwrap()
        );
        let restored = restore(&wire).unwrap();
        assert_eq!(restored.toolpaths, paths);
        assert_eq!(restored.toolpaths.options(), limits);
        // Restored, the same bytes again.
        assert_eq!(serde_json::to_value(&restored).unwrap(), wire);
        // An empty program round-trips too.
        let empty = serde_json::to_value(program(ValidatedPaths::default())).unwrap();
        assert_eq!(empty["toolpaths"], json!([]));
        assert_eq!(empty["toolpath_limits"], json!([]));
        let restored = restore(&empty).unwrap();
        assert!(restored.toolpaths.is_empty());
        assert_eq!(serde_json::to_value(&restored).unwrap(), empty);
    }

    #[test]
    fn missing_mismatched_or_failing_limits_refuse_the_program() {
        fn limits(wire: &mut Value) -> &mut Vec<Value> {
            wire["toolpath_limits"].as_array_mut().unwrap()
        }
        let (paths, _) = published();
        let wire = serde_json::to_value(program(paths)).unwrap();
        let refused = |edit: &dyn Fn(&mut Value), expected: &str| {
            let mut edited = wire.clone();
            edit(&mut edited);
            let error = restore(&edited).err().expect("the edit is refused");
            assert!(error.contains(expected), "{expected}: {error}");
        };
        refused(
            &|wire| {
                wire.as_object_mut()
                    .unwrap()
                    .shift_remove("toolpath_limits");
            },
            "missing field `toolpath_limits`",
        );
        refused(
            &|wire| {
                limits(wire).pop();
            },
            "3 toolpaths with limits for 2",
        );
        refused(
            &|wire| limits(wire).push(serde_json::to_value(ValidateOptions::default()).unwrap()),
            "3 toolpaths with limits for 4",
        );
        // Each path under another's limits: the rough path exceeds the loose
        // limits' finishing budget, the gapped path the events' continuity.
        refused(
            &|wire| limits(wire).swap(0, 1),
            "Toolpath 1 (rough) fails its limits",
        );
        refused(
            &|wire| limits(wire)[1] = limits(wire)[2].clone(),
            "Toolpath 2 (gapped) fails its limits",
        );
        // Limits that are no limits at all.
        refused(
            &|wire| limits(wire)[2]["axis_lever"] = json!(-1.0),
            "Toolpath 3 (note) fails its limits",
        );
        refused(
            &|wire| limits(wire)[2]["continuity"] = Value::Null,
            "invalid type: null",
        );
        refused(
            &|wire| limits(wire)[0]["budget"]["total"] = json!(-0.05),
            "tolerance total must be finite and positive",
        );
        refused(
            &|wire| limits(wire)[0]["extra"] = json!(1),
            "unknown field `extra`",
        );
        // A path with no spans, or one with a gap past its own 0.5 mm.
        refused(
            &|wire| wire["toolpaths"][2]["spans"] = json!([]),
            "Toolpath 3 (note) fails its limits",
        );
        let wider = path(
            "gapped",
            vec![
                cut(Point3::ZERO, Point3::X),
                cut(Point3::new(1.75, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)),
            ],
        );
        let wider = serde_json::to_value(wider).unwrap();
        refused(
            &|wire| wire["toolpaths"][1] = wider.clone(),
            "Toolpath 2 (gapped) fails its limits",
        );
        // The unchanged bytes still restore.
        assert!(restore(&wire).is_ok());
        // An empty program needs its limits too: no paths is not leave to
        // drop the field.
        let mut empty = serde_json::to_value(program(ValidatedPaths::default())).unwrap();
        empty
            .as_object_mut()
            .unwrap()
            .shift_remove("toolpath_limits");
        let error = restore(&empty).err().expect("missing limits are refused");
        assert!(error.contains("missing field `toolpath_limits`"), "{error}");
    }

    /// Three paths of a fourth-axis setup at A0, A90 and A180 by tool axis.
    /// The last starts with a spindle start, coolant and a comment, and has
    /// limits of its own.
    mod indexed {
        use chipwise_geom::Aabb3;
        use chipwise_kinematics::{MachineModel, Setup, profiles};
        use chipwise_toolpath::{CoolantMode, SpindleDirection};

        use super::*;
        use crate::{Operation, OperationOutcome, spec::OpKind, spec::heights::KEY};

        fn turned(op: &str, leading: Vec<Span>, axis: Unit3, from: Point3) -> Toolpath {
            let to = from - axis.get() * 10.0;
            let mut spans = leading;
            spans.extend([
                Span::ConstantAxis {
                    axis,
                    moves: vec![Move {
                        curve: Curve3::Line { from, to },
                        kind: MoveKind::Rapid,
                        feed: Feed::Rapid,
                        tag: Default::default(),
                    }],
                },
                Span::ConstantAxis {
                    axis,
                    moves: vec![Move {
                        curve: Curve3::Line {
                            from: to,
                            to: to + Point3::X,
                        },
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(300.0),
                        tag: Default::default(),
                    }],
                },
                Span::Event(MachineEvent::Comment(format!("{op} done"))),
            ]);
            path(op, spans)
        }

        fn inputs() -> ([Toolpath; 3], [ValidateOptions; 3]) {
            let leading = vec![
                Span::Event(MachineEvent::Spindle {
                    rpm: 9_000.0,
                    direction: SpindleDirection::Cw,
                }),
                Span::Event(MachineEvent::Coolant(CoolantMode::Flood)),
                Span::Event(MachineEvent::Comment("A180".into())),
            ];
            let paths = [
                turned("a0", Vec::new(), Unit3::Z, Point3::new(0.0, 0.0, 20.0)),
                turned("a90", Vec::new(), Unit3::Y, Point3::new(0.0, 20.0, 0.0)),
                turned("a180", leading, Unit3::NEG_Z, Point3::new(0.0, 0.0, -20.0)),
            ];
            let own = ValidateOptions {
                axis_lever: 30.0,
                budget: ToleranceBudget::roughing(),
                ..ValidateOptions::default()
            };
            let default = ValidateOptions::default();
            (paths, [default, default, own])
        }

        fn publish(paths: &[Toolpath], limits: &[ValidateOptions]) -> ValidatedPaths {
            paths
                .iter()
                .zip(limits)
                .map(|(path, limits)| ValidatedToolpath::restore(path.clone(), limits).unwrap())
                .collect()
        }

        /// Each operation's outcome, with a contact kept on each of `spans`
        /// and one error that names no span.
        fn findings(spans: &[(&str, &[u32])]) -> Vec<OperationOutcome> {
            use chipwise_camcore::pipeline::PathCollision;
            spans
                .iter()
                .map(|(id, spans)| {
                    let contacts: Vec<_> = spans
                        .iter()
                        .map(|&span| chipwise_finding::Finding {
                            source: Some(chipwise_finding::Span { span, index: 0 }),
                            ..PathCollision::stock_contact(chipwise_stockview::Component::Holder)
                        })
                        .collect();
                    serde_json::from_value(json!({
                        "id":id, "status":"planned", "retained_contacts":contacts,
                        "errors":[{"code":"left_out", "text":"a cut was left out"}],
                    }))
                    .unwrap()
                })
                .collect()
        }

        /// The span each kept contact names. The error that names none
        /// stays as it was.
        fn spans(outcome: &OperationOutcome) -> Vec<u32> {
            assert_eq!(
                outcome["errors"],
                json!([{"code":"left_out", "text":"a cut was left out"}])
            );
            outcome
                .retained_contacts()
                .iter()
                .map(|contact| contact.source.unwrap().span)
                .collect()
        }

        fn operations() -> Vec<Operation> {
            ["a0", "a90", "a180"]
                .map(|id| Operation {
                    id: id.into(),
                    readouts: json!({KEY: {"used": {}}}),
                    ..Operation::new(OpKind::Roughing)
                })
                .into()
        }

        fn setup() -> (MachineModel, Setup, Aabb3) {
            let bounds = Aabb3::from_points([Point3::splat(-5.0), Point3::splat(5.0)]);
            (
                profiles::named("xyza-table").unwrap(),
                Setup::default(),
                bounds,
            )
        }

        /// Where `next` takes the boundary from `previous`, and the boundary.
        fn expected(previous: &Toolpath, next: &Toolpath, at: usize) -> (Vec<Span>, Value) {
            let (machine, mount, bounds) = setup();
            let boundary =
                chipwise_ops_rotary::indexed::boundary(previous, next, &machine, &mount, bounds)
                    .unwrap()
                    .unwrap();
            let Span::Reposition { from, to, via, .. } = &boundary else {
                unreachable!()
            };
            assert_eq!(
                (Some(*from), Some(*to)),
                (previous.end_pose(), next.start_pose())
            );
            let between = crate::engine::heights::between_orientations(via).unwrap();
            let mut spans = next.spans.clone();
            spans.insert(at, boundary);
            (spans, between)
        }

        /// Connect `paths` with their own `limits`, A90 left out first when
        /// `without_a90`, as a failed sweep leaves it out.
        fn connect(
            paths: &[Toolpath],
            limits: &[ValidateOptions],
            without_a90: bool,
            outcomes: &mut [OperationOutcome],
            operations: &mut [Operation],
        ) -> Result<ValidatedPaths, String> {
            let (machine, mount, bounds) = setup();
            let mut published = publish(paths, limits);
            if without_a90 {
                published.retain(|path, _| path.op.0 != "a90");
            }
            crate::connect_indexes(
                &mut published,
                outcomes,
                operations,
                &machine,
                &mount,
                bounds,
            )?;
            Ok(published)
        }

        #[test]
        fn each_turn_gets_a_boundary_after_leading_events_and_its_findings_move_exactly() {
            let (paths, limits) = inputs();
            let mut outcomes =
                findings(&[("a0", &[1]), ("a90", &[0, 1, 2]), ("a180", &[0, 3, 4, 5])]);
            let mut operations = operations();
            let published =
                connect(&paths, &limits, false, &mut outcomes, &mut operations).unwrap();
            assert_eq!(published.options(), limits);
            assert_eq!(published[0], paths[0]);
            // No leading event on A90: its boundary goes first.
            let (a90, between) = expected(&paths[0], &paths[1], 0);
            assert_eq!(published[1].spans, a90);
            assert_eq!(operations[1].readouts[KEY]["used"]["between"], between);
            // A180 keeps its spindle, coolant and comment first, and turns
            // from where A90 ends.
            let (a180, _) = expected(&paths[1], &paths[2], 3);
            assert_eq!(published[2].spans, a180);
            for (path, limits) in published.iter().zip(&limits) {
                assert_eq!(path.validate(limits), Ok(()));
            }
            // A0 is joined to nothing before it.
            assert!(operations[0].readouts[KEY]["used"].get("between").is_none());
            assert_eq!(spans(&outcomes[0]), [1]);
            // Every finding names the span it named before, now past the
            // boundary or still before it; none names the boundary.
            assert_eq!(spans(&outcomes[1]), [1, 2, 3]);
            assert_eq!(spans(&outcomes[2]), [0, 4, 5, 6]);
            // A contact that moved is still the same contact of the same
            // parts: only its place in the path changed.
            let moved = &outcomes[1].retained_contacts()[0];
            assert_eq!(moved.tool_part, Some(chipwise_finding::ToolPart::Holder));
            assert_eq!(moved.source.unwrap().index, 0);
        }

        #[test]
        fn an_existing_turn_keeps_its_height_and_finding_indices() {
            let (mut paths, limits) = inputs();
            let (spans_with_turn, between) = expected(&paths[0], &paths[2], 3);
            paths[2].spans = spans_with_turn;
            let mut outcomes = findings(&[("a180", &[0, 3, 5])]);
            let mut operations = operations();
            let published = connect(&paths, &limits, true, &mut outcomes, &mut operations).unwrap();
            assert_eq!(published[1], paths[2]);
            assert_eq!(operations[2].readouts[KEY]["used"]["between"], between);
            assert_eq!(spans(&outcomes[0]), [0, 3, 5]);
        }

        #[test]
        fn a_path_left_out_takes_its_turn_with_it() {
            let (paths, limits) = inputs();
            let mut outcomes = findings(&[("a180", &[0, 2, 3, 5])]);
            let mut operations = operations();
            let published = connect(&paths, &limits, true, &mut outcomes, &mut operations).unwrap();
            assert_eq!(published.options(), [limits[0], limits[2]]);
            // A180 turns from A0's end, not A90's, after its leading events.
            let (a180, between) = expected(&paths[0], &paths[2], 3);
            assert_ne!(a180, expected(&paths[1], &paths[2], 3).0);
            assert_eq!(published[1].spans, a180);
            assert_eq!(published[1].validate(&limits[2]), Ok(()));
            assert_eq!(operations[2].readouts[KEY]["used"]["between"], between);
            assert!(operations[1].readouts[KEY]["used"].get("between").is_none());
            assert_eq!(spans(&outcomes[0]), [0, 2, 4, 6]);

            // A finding naming a span the path lacks is refused, not moved.
            let mut outcomes = findings(&[("a180", &[6])]);
            let error = connect(&paths, &limits, true, &mut outcomes, &mut operations).unwrap_err();
            assert_eq!(
                error,
                "a180: a finding names span 6, which the toolpath does not have"
            );
        }
    }
}
