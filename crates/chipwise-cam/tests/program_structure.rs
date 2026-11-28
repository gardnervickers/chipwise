use chipwise_cam::{Job, Part, Stock, analyse_step, plan};
use chipwise_post::PostedProgram;
use std::collections::BTreeMap;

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
    let lines = posted.text.lines().collect::<Vec<_>>();
    for change in &posted.tool_changes {
        let from = change.before_motion;
        let first = &setup.motions[from];
        let [start, end] = [first.curve.start(), first.curve.end()];
        assert_eq!(start[2], end[2], "T{} descends before XY", change.number);
        assert_ne!(
            start[..2],
            end[..2],
            "T{} does not traverse first",
            change.number
        );
        let block = lines[posted.motion_lines[from].first - 1];
        assert!(
            block.starts_with("G0 X") && !block.contains(" Z"),
            "{block}"
        );
    }
    let assignment = planned.readiness["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|issue| {
            issue["kind"] == "tool_changer_capacity"
                && issue["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("T31"))
        })
        .expect("the 12-slot profile warns about the T31 face mill");
    let slot = assignment["fix"]["number"]
        .as_u64()
        .expect("available slot");
    assert!((1..=12).contains(&slot));
    assert!(
        !posted
            .tool_changes
            .iter()
            .any(|change| u64::from(change.number) == slot)
    );
    assert!(
        assignment["fix"]["label"]
            .as_str()
            .unwrap()
            .starts_with("Renumber")
    );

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
    check_authored_order(&part, posted);
}

fn change_counts(posted: &PostedProgram) -> BTreeMap<u32, usize> {
    let mut counts = BTreeMap::new();
    for change in &posted.tool_changes {
        *counts.entry(change.number).or_default() += 1;
    }
    counts
}

fn check_authored_order(part: &Part, grouped: &PostedProgram) {
    let mut job = mold_job();
    job.prefs.keep_operation_order = true;
    let planned = plan(part, job).unwrap();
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
    let original = change_counts(posted);
    let grouped = change_counts(grouped);
    assert!(
        original.iter().any(|(number, changes)| {
            *changes > 1 && grouped.get(number).is_some_and(|grouped| grouped < changes)
        }),
        "expected to remove a cutter reload: authored {original:?}, grouped {grouped:?}",
    );
}
