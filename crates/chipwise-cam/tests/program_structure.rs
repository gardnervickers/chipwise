use chipwise_cam::{Job, Stock, analyse_step, plan};

fn mold_job() -> Job {
    let mut job = Job {
        stock: Stock::Offsets {
            min: [2., 2., 1.],
            max: [2., 2., 1.],
        },
        ..Job::default()
    };
    job.tools.shortest_stickout = Some(true);
    job
}

#[test]
fn mold_finishes_with_the_current_tool_and_reports_all_cutters() {
    let part = analyse_step(include_bytes!("../../../cam/samples/mold.step")).unwrap();
    let planned = plan(&part, mold_job()).unwrap();
    assert!(
        planned.export.eligible,
        "{:?}",
        planned.export.blocking_reasons
    );
    let setup = &planned.programs[0];
    let posted = setup.posted.as_ref().expect("verified LinuxCNC program");
    let mut logical = planned
        .job
        .operations
        .iter()
        .filter(|op| op.setup == setup.setup)
        .collect::<Vec<_>>();
    let order = |name| {
        setup
            .operations
            .iter()
            .position(|range| {
                logical
                    .iter()
                    .any(|op| op.id == range.id && op.name.starts_with(name))
            })
            .unwrap()
    };
    assert_eq!(order("Face stock"), 0);
    assert_eq!(order("Rough stock"), 1);
    assert!(order("Finish top face") < order("Parallel surface finish"));
    assert!(order("Parallel surface finish") < order("Cross finish surface"));
    assert!(order("Cross finish surface") < order("Rest finish shallow contours"));
    assert_eq!(order("Mill outside profile"), setup.operations.len() - 1);

    let floor = logical
        .iter()
        .find(|op| op.tool_ids.len() > 1)
        .expect("floor and rest cutters");
    let range = setup
        .operations
        .iter()
        .find(|range| range.id == floor.id)
        .unwrap();
    let motion_tools = setup.motions[range.start as usize..range.end as usize]
        .iter()
        .map(|motion| motion.tool.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        motion_tools,
        floor.tool_ids.iter().map(String::as_str).collect()
    );
    assert!(posted.text.contains("Finish floor Z-11"));
    assert!(!posted.text.contains(&floor.id));
    assert!(posted.tool_changes.len() < 10, "{:?}", posted.tool_changes);

    logical.sort_by_key(|op| op.planned_order.or(op.order));
    let shown_order = logical
        .into_iter()
        .filter(|op| !op.tool_ids.is_empty())
        .map(|op| op.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        shown_order,
        setup
            .operations
            .iter()
            .map(|range| range.id.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn mold_can_keep_the_operation_order() {
    let part = analyse_step(include_bytes!("../../../cam/samples/mold.step")).unwrap();
    let mut job = mold_job();
    job.prefs.keep_operation_order = true;
    let planned = plan(&part, job).unwrap();
    let setup = &planned.programs[0];
    let posted = setup.posted.as_ref().expect("verified LinuxCNC program");
    let order = planned
        .job
        .operations
        .iter()
        .filter(|op| !op.tool_ids.is_empty())
        .map(|op| op.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        setup
            .operations
            .iter()
            .map(|range| range.id.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        planned
            .job
            .operations
            .iter()
            .all(|op| op.planned_order.is_none())
    );
    assert!(
        posted.text.find("Parallel surface finish").unwrap()
            < posted.text.find("Finish top face").unwrap()
    );
}
