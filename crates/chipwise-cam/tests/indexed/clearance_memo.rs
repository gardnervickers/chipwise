//! Lowering takes its reposition clearance answers from a memo: facing two
//! flats of the four-flat block, a quarter turn apart.

use chipwise_cam::chain as product;
use chipwise_kinematics::lower::LowerControl;

use super::*;

fn two_faces() -> (Case, MachineModel, BTreeMap<String, Joints>) {
    let mut case = four_flat();
    case.fixtures.clear();
    let machine = profiles::named("xyza-table").unwrap();
    let setup = Setup::default();
    let stock = blank(&case);
    let mut indexes = BTreeMap::new();
    let mut near = [0.0; 6];
    for angle in [0.0, 90.0] {
        let index = index(&machine, &setup, a_axis(angle), near);
        near = index.joints;
        let path = Planner {
            case: &case,
            machine: &machine,
            setup: &setup,
            stock: &stock,
            index: &index,
        }
        .facing(&format!("a{angle}"), 1.3);
        indexes.insert(path.op.0.clone(), near);
        push(&mut case, path, &["a0"], &machine, &setup);
    }
    (case, machine, indexes)
}

#[test]
fn xyz_starts_and_located_failures_agree_across_clients() {
    let (case, _, _) = two_faces();
    let machine = profiles::named("xyz").unwrap().without_bodies();
    let stock = blank(&case);
    let scene = product::clearance_scene(&case.part, &[], 0.0).unwrap();
    let paths = clone_paths(&case);
    let assembly = case.tools[0].assembly().unwrap();
    let tools = BTreeMap::from([(
        paths[0].tool.0.clone(),
        LowerTool {
            assembly: &assembly,
            axis_lever_mm: None,
        },
    )]);
    let mut setup = Setup::default();
    for explicit in [false, true] {
        let single = &paths[..1];
        let host = product::lower(
            product::LowerInput {
                paths: single,
                machine: &machine,
                setup: &setup,
                tolerance: budget(),
                scene: &scene,
                stock: &stock,
                tools: &tools,
                remember: None,
            },
            &Default::default(),
        )
        .unwrap();
        let batch = chain::lower(LowerInput {
            paths: single,
            machine: &machine,
            setup: &setup,
            tolerance: budget(),
            scene: &scene,
            stock: &stock,
            tools: &tools,
        })
        .unwrap();
        assert_eq!(host.lowered, batch.lowered);
        assert_eq!(batch.options().xyz_entry_clearance_z.is_some(), !explicit);
        setup.start_joints = Some(host.lowered.moves().next().unwrap().from);
    }
    // A three-axis machine cannot reach the second face.
    let host = product::lower(
        product::LowerInput {
            paths: &paths,
            machine: &machine,
            setup: &setup,
            tolerance: budget(),
            scene: &scene,
            stock: &stock,
            tools: &tools,
            remember: None,
        },
        &Default::default(),
    )
    .unwrap_err()
    .finding();
    let batch = chain::lower(LowerInput {
        paths: &paths,
        machine: &machine,
        setup: &setup,
        tolerance: budget(),
        scene: &scene,
        stock: &stock,
        tools: &tools,
    })
    .unwrap_err();
    assert_eq!(host.op.as_deref(), Some(paths[1].op.0.as_str()));
    assert_eq!(batch.finding.as_deref(), Some(&host));
}

#[test]
fn all_used_assemblies_contribute_to_the_shared_sweep() {
    let (case, machine, _) = two_faces();
    let mut paths = clone_paths(&case);
    let flat = case.tools[0].assembly().unwrap();
    let mut other = tool(ToolKind::BallEndmill);
    other.definition.stickout = Some(5.0);
    let ball = other.assembly().unwrap();
    paths[1].tool = ToolId("ball".into());
    let tools = BTreeMap::from([
        (
            paths[0].tool.0.clone(),
            LowerTool {
                assembly: &flat,
                axis_lever_mm: None,
            },
        ),
        (
            "ball".into(),
            LowerTool {
                assembly: &ball,
                axis_lever_mm: None,
            },
        ),
    ]);
    let result = chain::lower(LowerInput {
        paths: &paths,
        machine: &machine,
        setup: &Setup::default(),
        tolerance: budget(),
        scene: &product::clearance_scene(&case.part, &[], 0.0).unwrap(),
        stock: &blank(&case),
        tools: &tools,
    })
    .unwrap();
    let stock = blank(&case);
    let scene = product::clearance_scene(&case.part, &[], 0.0).unwrap();
    let radius = |assembly| {
        chipwise_camcore::link::lowering_clearance(&scene, assembly, Some(&stock))
            .unwrap()
            .clearance_radius_mm()
    };
    assert_eq!(
        result.options().clearance_radius_mm,
        radius(&flat).max(radius(&ball))
    );
    assert_ne!(flat.reach(), ball.reach());
    assert_eq!(
        result.options().tool_axis_levers[&paths[0].tool.0],
        flat.reach()
    );
    assert_eq!(result.options().tool_axis_levers["ball"], ball.reach());
}

/// Face A0 and A90 and lower both, through the memo when one is given.
fn lowered(memo: Option<&product::ClearanceMemo>) -> chipwise_kinematics::Lowered {
    let (case, machine, indexes) = two_faces();
    let mut setup = Setup::default();
    let stock = blank(&case);
    let paths = clone_paths(&case);
    let assemblies = case
        .tools
        .iter()
        .map(|tool| (tool.id().to_owned(), tool.assembly().unwrap()))
        .collect::<BTreeMap<_, _>>();
    let tools = assemblies
        .iter()
        .map(|(id, assembly)| {
            (
                id.clone(),
                product::LowerTool {
                    assembly,
                    axis_lever_mm: None,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    setup.gauge_lengths.extend(
        assemblies
            .iter()
            .map(|(id, assembly)| (id.clone(), assembly.reach())),
    );
    let scene = product::clearance_scene(&case.part, &[], 0.0).unwrap();
    let built_from = product::BlendScene {
        part: &case.part,
        fixtures: &[],
        allowance: 0.0,
        blank: StockBlank::Box(Aabb3 {
            min: Point3::new(-2.0, -1.58, -1.58),
            max: Point3::new(2.0, 1.58, 1.58),
        }),
        blank_tolerance: 0.008,
    };
    let input = || product::LowerInput {
        paths: &paths,
        machine: &machine,
        setup: &setup,
        tolerance: budget(),
        scene: &scene,
        stock: &stock,
        remember: memo.map(|memo| (memo, &built_from)),
        tools: &tools,
    };
    let control = LowerControl::default();
    let host = product::lower(input(), &control).unwrap();
    if memo.is_none() {
        let (gate, posted) = lower_and_post(&case, &machine, &setup).unwrap();
        assert_eq!(host.lowered, gate.lowered);
        let dialect = chain::lookup_dialect("iso-tcp").unwrap();
        let assignments = case
            .tools
            .iter()
            .map(|tool| {
                (
                    tool.id().to_owned(),
                    ToolAssignment {
                        number: tool.number(),
                        length_register: tool.number(),
                        comment: None,
                    },
                )
            })
            .collect();
        let post = |job| {
            product::post(
                job,
                product::PostInput {
                    dialect: dialect.as_ref(),
                    options: &Default::default(),
                    assignments: &assignments,
                    operation_names: &BTreeMap::new(),
                    work_offset: WorkOffset::G54,
                    header_comments: &[],
                },
            )
        };
        let after_first = commit(&start_stock(&case), &paths[0], &case);
        let incoming: BTreeMap<_, std::sync::Arc<dyn chipwise_stockview::StockSnapshot>> =
            BTreeMap::from([(
                paths[1].op.0.clone(),
                std::sync::Arc::new(after_first)
                    as std::sync::Arc<dyn chipwise_stockview::StockSnapshot>,
            )]);
        let indexed = product::lower_indexed(input(), &control, &indexes, &incoming).unwrap();
        assert_eq!(indexed.options().indexed_rotaries, indexes);
        let preview =
            product::lower_collision_preview(input(), &control, &indexes, &incoming).unwrap();
        assert_eq!(preview.lowered, indexed.lowered);
        assert!(matches!(post(&preview), Err(chain::ChainError::Input(_))));
        assert!(post(&indexed).is_ok());
        let output = post(&host).unwrap();
        assert_eq!(output.text, posted.program.text);
        assert_eq!(
            serde_json::to_value(output.move_lines).unwrap(),
            serde_json::to_value(posted.program.move_lines).unwrap()
        );
    }
    host.lowered
}

/// The first lowering keeps what it checked; the second asks nothing new.
/// Both lower what lowering without the memo does. The quarter turn between
/// the flats itself is cleared by one rotation certificate above the block,
/// which asks the memo nothing.
#[test]
fn a_second_lowering_takes_its_clearance_answers_from_the_memo() {
    let memo = product::ClearanceMemo::default();
    let plain = lowered(None);
    assert!(
        plain.items.iter().any(|item| matches!(
            item,
            LoweredItem::Reposition(reposition)
                if reposition.expanded.iter().any(|motion| motion.from[3] != motion.to[3])
        )),
        "the flats are a turn apart"
    );
    assert_eq!(lowered(Some(&memo)), plain);
    let (reused, checked) = memo.counts();
    assert_eq!(lowered(Some(&memo)), plain);
    assert_eq!(
        memo.counts(),
        (reused + checked, checked),
        "every question was answered from the first lowering"
    );
}
