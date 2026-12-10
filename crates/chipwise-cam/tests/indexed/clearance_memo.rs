//! Lowering takes its reposition clearance answers from a memo: facing two
//! flats of the four-flat block, a quarter turn apart.

use chipwise_cam::chain as product;
use chipwise_kinematics::lower::LowerControl;

use super::*;

/// Face A0 and A90 and lower both, through the memo when one is given.
fn lowered(memo: Option<&product::ClearanceMemo>) -> chipwise_kinematics::Lowered {
    let mut case = four_flat();
    let machine = profiles::named("xyza-table").unwrap();
    let mut setup = Setup::default();
    let stock = blank(&case);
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
        push(&mut case, path, &["a0"], &machine, &setup);
    }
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
    product::lower(
        product::LowerInput {
            paths: &paths,
            machine: &machine,
            setup: &setup,
            tolerance: budget(),
            scene: &scene,
            stock: &stock,
            remember: memo.map(|memo| (memo, &built_from)),
            tools: &tools,
        },
        &LowerControl {
            cancel: None,
            progress: None,
        },
    )
    .unwrap()
    .lowered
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
