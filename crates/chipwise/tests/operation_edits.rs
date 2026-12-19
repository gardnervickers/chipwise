//! A host authors a toolpath without workbench keys or raw JSON.
use chipwise::{
    Document, Engine, EngineOptions, Error, Job, Part, PlanControl,
    config::{CommandId, Edit, OptionSource, OptionValue, TargetFilter, settings},
    job::{OperationTargets, Setup},
};

fn cube() -> (Document, String) {
    let mut job = Job::default();
    job.setups.push(Setup::default());
    let part = Part::from_step(include_bytes!(
        "../../../cam/fixtures/step-units/cube-mm.step"
    ))
    .unwrap();
    let mut doc = Document::new(part, job);
    let mut targets = OperationTargets::default();
    targets.filter = Some(TargetFilter::One("allTopFaces".into()));
    let id = doc
        .apply(Edit::Add {
            setup: "top",
            command: CommandId::FaceStock,
            method: "face",
            targets,
        })
        .unwrap()
        .operation
        .unwrap();
    (doc, id)
}

#[test]
fn typed_edits_are_atomic_and_survive_a_document_round_trip() {
    let (mut doc, id) = cube();
    let initial = doc.save();
    let rev = doc.rev();
    for (setting, value) in [
        (&settings::FEED, OptionValue::Number(-1.)),
        (&settings::FEED, OptionValue::Number(f64::NAN)),
        (&settings::FEED, OptionValue::Flag(true)),
        (&settings::PITCH, OptionValue::Number(1.)),
    ] {
        assert!(matches!(
            doc.apply(Edit::Set {
                operation: &id,
                setting,
                value
            }),
            Err(Error::InvalidJob(_))
        ));
        assert_eq!(doc.rev(), rev);
        assert_eq!(doc.save(), initial);
    }
    let applied = doc
        .apply(Edit::Rename {
            operation: &id,
            name: "Top pass",
        })
        .unwrap();
    assert_eq!(applied.rev.get(), rev.get() + 1);
    doc.apply(Edit::Set {
        operation: &id,
        setting: &settings::PASS_ANGLE,
        value: OptionValue::Number(0.),
    })
    .unwrap();
    let mut copy = Document::load(doc.part().clone(), &doc.save()).unwrap();
    assert_eq!(copy.job().operations[0].name, "Top pass");
    assert_eq!(copy.job().operations[0].overrides.len(), 1);
    copy.apply(Edit::Reset {
        operation: &id,
        setting: &settings::PASS_ANGLE,
    })
    .unwrap();
    assert!(copy.job().operations[0].overrides.is_empty());
    let other = copy.apply(Edit::Duplicate(&id)).unwrap().operation.unwrap();
    assert_ne!(id, other);
    copy.apply(Edit::Delete(&other)).unwrap();
    assert_eq!(copy.job().operations.len(), 1);
}

#[test]
fn resolution_uses_the_matching_snapshot_and_expands_the_top_filter() {
    let (mut doc, id) = cube();
    let cutter = OptionValue::Text("em4".into());
    doc.apply(Edit::Set {
        operation: &id,
        setting: &settings::TOOL,
        value: cutter.clone(),
    })
    .unwrap();
    let feed = OptionValue::Number(123.45);
    doc.apply(Edit::Set {
        operation: &id,
        setting: &settings::FEED,
        value: feed.clone(),
    })
    .unwrap();
    let engine = Engine::new(EngineOptions::default());
    let plan = engine.plan(&doc, &PlanControl::default()).unwrap();
    let operations = doc.resolve(&plan).unwrap();
    let op = operations.iter().find(|op| op.id == id).unwrap();
    assert_eq!(op.command, Some(CommandId::FaceStock));
    let option = op.option(&settings::FEED).unwrap();
    assert_eq!(option.requested.as_ref(), Some(&feed));
    assert_eq!(option.effective.as_ref(), Some(&feed), "{op:?}");
    assert_eq!(option.source, OptionSource::Override);
    assert!(op.requested_targets.as_ref().unwrap().filter.is_some());
    assert_eq!(op.targets.as_ref().unwrap().faces.len(), 1, "{op:?}");
    let tool = op.option(&settings::TOOL).unwrap();
    assert_eq!(tool.effective.as_ref(), Some(&cutter));
    assert_eq!(tool.source, OptionSource::Override);
    assert!(
        op.option(&settings::TOTAL_DEPTH)
            .unwrap()
            .effective
            .is_some()
    );
    let mut with_tool = Document::load(doc.part().clone(), &doc.save()).unwrap();
    with_tool
        .apply(Edit::Reset {
            operation: &id,
            setting: &settings::TOOL,
        })
        .unwrap();
    let cleared = engine.plan(&with_tool, &PlanControl::default()).unwrap();
    assert!(cleared.toolpaths("top").is_empty());
    assert!(
        with_tool
            .resolve(&cleared)
            .unwrap()
            .iter()
            .find(|op| op.id == id)
            .unwrap()
            .option(&settings::TOOL)
            .unwrap()
            .effective
            .is_none()
    );
    let mut other = Document::load(doc.part().clone(), &doc.save()).unwrap();
    while other.rev() < doc.rev() {
        other.edit(|_| ());
    }
    assert_eq!(doc.rev(), other.rev());
    assert!(matches!(other.resolve(&plan), Err(Error::Stale)));
    doc.apply(Edit::Enable {
        operation: &id,
        enabled: false,
    })
    .unwrap();
    assert!(matches!(doc.resolve(&plan), Err(Error::Stale)));
}

#[test]
fn editing_one_tab_dimension_preserves_its_siblings() {
    let (mut doc, id) = cube();
    doc.apply(Edit::Method {
        operation: &id,
        command: CommandId::Profile,
        method: "contour",
    })
    .unwrap();
    doc.apply(Edit::Targets {
        operation: &id,
        targets: OperationTargets::default(),
    })
    .unwrap();
    assert!(
        doc.apply(Edit::Set {
            operation: &id,
            setting: &settings::TAB_WIDTH,
            value: OptionValue::Number(2.5)
        })
        .is_err()
    );
    for (setting, value) in [
        (&settings::TABS, OptionValue::Flag(true)),
        (&settings::TAB_WIDTH, OptionValue::Number(2.5)),
        (&settings::TAB_HEIGHT, OptionValue::Number(1.75)),
        (&settings::TAB_PLANE, OptionValue::Text("center".into())),
    ] {
        doc.apply(Edit::Set {
            operation: &id,
            setting,
            value,
        })
        .unwrap();
    }
    let tabs = &doc.job().operations[0].overrides[settings::TABS.native];
    assert_eq!(tabs[settings::TAB_WIDTH.native], 2.5);
    assert_eq!(tabs[settings::TAB_HEIGHT.native], 1.75);
    doc.apply(Edit::Reset {
        operation: &id,
        setting: &settings::TAB_WIDTH,
    })
    .unwrap();
    let tabs = &doc.job().operations[0].overrides[settings::TABS.native];
    assert_eq!(tabs[settings::TAB_WIDTH.native], 3);
    assert_eq!(tabs[settings::TAB_HEIGHT.native], 1.75);
    assert_eq!(tabs[settings::TAB_PLANE.native], "center");
    assert!(
        doc.apply(Edit::Set {
            operation: &id,
            setting: &settings::TAB_PLANE,
            value: OptionValue::Text("top".into()),
        })
        .is_err()
    );
    doc.apply(Edit::Reset {
        operation: &id,
        setting: &settings::TAB_PLANE,
    })
    .unwrap();
    let tabs = &doc.job().operations[0].overrides[settings::TABS.native];
    assert!(tabs.get(settings::TAB_PLANE.native).is_none());
    assert_eq!(tabs[settings::TAB_HEIGHT.native], 1.75);
    assert_eq!(tabs[settings::TAB_COUNT.native], 4);
    doc.apply(Edit::Set {
        operation: &id,
        setting: &settings::TABS,
        value: OptionValue::Flag(false),
    })
    .unwrap();
    assert!(doc.job().operations[0].overrides[settings::TABS.native].is_null());
    doc.apply(Edit::Reset {
        operation: &id,
        setting: &settings::TABS,
    })
    .unwrap();
    assert!(
        !doc.job().operations[0]
            .overrides
            .contains_key(settings::TABS.native)
    );
}

#[test]
fn native_finish_boundaries_and_linked_limits_are_checked_together() {
    use chipwise::config::{BoundarySource, BoundarySpec, Orientation, ToolContainment};
    let (mut doc, id) = cube();
    doc.apply(Edit::Method {
        operation: &id,
        command: CommandId::FinishFaces,
        method: "parallel",
    })
    .unwrap();
    doc.apply(Edit::Orientation {
        operation: &id,
        orientation: Some(Orientation::Rotary {
            a: Some(-30.),
            b: None,
            c: None,
        }),
    })
    .unwrap();
    assert!(matches!(
        doc.job().operations[0].orientation,
        Some(Orientation::Rotary { a: Some(-30.), .. })
    ));
    doc.apply(Edit::Orientation {
        operation: &id,
        orientation: None,
    })
    .unwrap();
    assert!(doc.job().operations[0].orientation.is_none());
    doc.apply(Edit::Set {
        operation: &id,
        setting: &settings::BOUNDARY,
        value: OptionValue::Boundary(BoundarySpec {
            source: BoundarySource::Rectangle {
                min_x: -1.,
                max_x: 1.,
                min_y: -1.,
                max_y: 1.,
            },
            mode: ToolContainment::Inside,
            offset: 0.,
        }),
    })
    .unwrap();
    doc.apply(Edit::Set {
        operation: &id,
        setting: &settings::SLOPE_MIN,
        value: OptionValue::Number(55.),
    })
    .unwrap();
    let before = doc.save();
    assert!(matches!(
        doc.apply(Edit::Set {
            operation: &id,
            setting: &settings::SLOPE_MAX,
            value: OptionValue::Number(50.)
        }),
        Err(Error::InvalidJob(_))
    ));
    assert_eq!(doc.save(), before);
}

#[test]
fn finish_link_points_are_finite_typed_part_coordinates() {
    let (mut doc, id) = cube();
    let pin = |point| Edit::Set {
        operation: &id,
        setting: &settings::FINISH_START,
        value: OptionValue::Point(point),
    };
    let start = [-4., 6., 8.];
    assert!(doc.apply(pin(start)).is_err());
    doc.apply(Edit::Method {
        operation: &id,
        command: CommandId::FinishFaces,
        method: "parallel",
    })
    .unwrap();
    let before = doc.save();
    assert!(doc.apply(pin([1., f64::NAN, 2.])).is_err());
    assert_eq!(doc.save(), before);
    doc.apply(pin(start)).unwrap();
    let mut loaded = Document::load(doc.part().clone(), &doc.save()).unwrap();
    assert_eq!(
        loaded.job().operations[0].overrides[settings::FINISH_START.native],
        serde_json::json!(start)
    );
    loaded
        .apply(Edit::Reset {
            operation: &id,
            setting: &settings::FINISH_START,
        })
        .unwrap();
    assert!(
        !loaded.job().operations[0]
            .overrides
            .contains_key(settings::FINISH_START.native)
    );
}

#[test]
fn a_reach_pick_must_resolve_on_the_bound_part() {
    let (mut doc, id) = cube();
    let pick = |face: &str| Edit::Set {
        operation: &id,
        setting: &settings::REACH_POINT,
        value: OptionValue::Face {
            face: face.to_owned(),
        },
    };
    assert!(doc.apply(pick("face-999999")).is_err());
    doc.apply(pick("face-0")).unwrap();
    let reach = &doc.job().operations[0].overrides[settings::REACH_POINT.native];
    assert_eq!(reach.as_array().unwrap().len(), 3);
    doc.apply(Edit::Set {
        operation: &id,
        setting: &settings::STICKOUT,
        value: OptionValue::Number(12.),
    })
    .unwrap();
    assert!(
        !doc.job().operations[0]
            .overrides
            .contains_key(settings::REACH_POINT.native)
    );
}
