//! A program posted one operation at a time is the program posted whole,
//! and stretches kept from an earlier post give the same program.

use std::sync::{Arc, Mutex};

use super::*;
use chipwise_post::PathMode;

/// Three operations, each starting its tool, spindle and coolant and
/// ending with a comment, cutting a short raster. The second operation
/// changes tool.
fn three_operations(profile: &str) -> Job {
    let rotary = if profile == "xyz" { 0. } else { 5. };
    let mut items = Vec::new();
    for op in 0..3 {
        let tool = usize::from(op == 1);
        items.push(LoweredItem::Event(MachineEvent::ToolChange {
            tool: ToolId(if tool == 1 { "second" } else { "tool" }.into()),
            number: if tool == 1 { 4 } else { 3 },
            length_register: if tool == 1 { 8 } else { 7 },
        }));
        items.push(LoweredItem::Event(MachineEvent::Spindle {
            rpm: 6000.,
            direction: SpindleDirection::Cw,
        }));
        items.push(LoweredItem::Event(MachineEvent::Coolant(
            CoolantMode::Flood,
        )));
        let y = 10. * op as f64;
        let points: Vec<Joints> = (0..8)
            .map(|i| {
                let x = if i % 2 == 0 { 0. } else { 20. };
                [x, y + i as f64, 2.0, rotary, 0., 0.]
            })
            .collect();
        for pair in points.windows(2) {
            let mut motion = movement(TcpMotion::Linear, pair[0], pair[1]);
            motion.op = op;
            motion.tool = tool;
            motion.spindle_rpm = Some(6000.);
            items.push(LoweredItem::Move(motion));
        }
        items.push(LoweredItem::Event(MachineEvent::Comment(format!(
            "end of {op}"
        ))));
    }
    let mut job = Job::new(profile, items);
    job.lowered.ops = (0..3).map(|i| OpId(format!("op-{i}"))).collect();
    job.lowered.tools.push(LoweredTool {
        id: ToolId("second".into()),
        gauge_length: Some(15.0),
    });
    job.setup.gauge_lengths.insert("second".into(), 15.0);
    job.tools.insert(
        "second".into(),
        ToolAssignment {
            number: 4,
            length_register: 8,
            comment: Some("Second tool".into()),
        },
    );
    job.names = (0..3)
        .map(|i| (format!("op-{i}"), format!("Operation {i}")))
        .collect();
    job
}

fn jobs() -> Vec<(&'static str, Job, Options)> {
    let blend = Options {
        path_mode: Some(PathMode::Blend),
        ..Options::default()
    };
    vec![
        ("linuxcnc-tcp", three_operations("xyz"), Options::default()),
        ("linuxcnc-tcp", three_operations("xyz"), blend),
        (
            "linuxcnc-tcp",
            three_operations("xyza-table-tcp"),
            Options::default(),
        ),
        (
            "linuxcnc-pivot",
            three_operations("xyza-table-tcp"),
            Options::default(),
        ),
    ]
}

#[test]
fn a_program_posted_by_operation_is_the_program_posted_whole() {
    for (dialect, job, options) in jobs() {
        let post = tcp::lookup(dialect).unwrap();
        let cut = tcp::post(&job.request(), post.as_ref(), &options).unwrap();
        let whole = tcp::post_whole(&job.request(), post.as_ref(), &options).unwrap();
        assert!(cut.text.contains("(OP 3: Operation 2)"), "{}", cut.text);
        // "second" sorts before "tool" but is used later.
        let tools: Vec<_> = cut
            .text
            .lines()
            .filter(|line| line.starts_with("(TOOL "))
            .collect();
        assert_eq!(tools.len(), 2);
        assert!(tools[0].starts_with("(TOOL T3 "));
        assert!(tools[1].starts_with("(TOOL T4 "));
        assert_eq!(cut.text, whole.text, "{dialect}");
        assert_eq!(format!("{cut:?}"), format!("{whole:?}"), "{dialect}");
    }
}

/// Posted stretches by content, with the counts taken and posted.
#[derive(Default)]
struct Table {
    kept: Mutex<BTreeMap<Vec<u8>, Arc<tcp::PostedStretch>>>,
    counts: Mutex<[usize; 2]>,
}

impl Table {
    fn key(key: &tcp::StretchKey<'_>) -> Vec<u8> {
        serde_json::to_vec(&(key, key.own)).unwrap()
    }
}

impl tcp::StretchStore for Table {
    fn load(&self, key: &tcp::StretchKey<'_>) -> Option<Arc<tcp::PostedStretch>> {
        let known = self.kept.lock().unwrap().get(&Self::key(key)).cloned();
        self.counts.lock().unwrap()[usize::from(known.is_none())] += 1;
        known
    }

    fn save(&self, key: &tcp::StretchKey<'_>, stretch: &Arc<tcp::PostedStretch>) {
        self.kept
            .lock()
            .unwrap()
            .insert(Self::key(key), stretch.clone());
    }
}

// Each operation reports the feeds its own cutting moves run at, in the
// order it first runs at them, the same posted whole, posted fresh by
// operation and taken from kept stretches, and the program is unchanged.
#[test]
fn each_operation_reports_its_cutting_feeds_from_fresh_and_kept_stretches() {
    let mut job = three_operations("xyz");
    let feeds = [
        [300., 200., 300., 250., 200., 300., 400.],
        [120.; 7],
        [500., 500., 450., 500., 500., 500., 500.],
    ];
    let mut moves = job.lowered.items.iter_mut().filter_map(|item| match item {
        LoweredItem::Move(motion) => Some(motion),
        _ => None,
    });
    for feed in feeds.into_iter().flatten() {
        moves.next().unwrap().feed = Feed::PerMinute(feed);
    }
    assert!(moves.next().is_none());
    let post = tcp::lookup("linuxcnc-tcp").unwrap();
    let options = Options::default();
    let whole = tcp::post_whole(&job.request(), post.as_ref(), &options).unwrap();
    let table = Table::default();
    // The first post keeps each stretch, the second takes them all.
    for _ in 0..2 {
        let kept = tcp::post_with_stretches(
            &job.request(),
            post.as_ref(),
            &options,
            None,
            Some(&table),
        )
        .unwrap();
        assert_eq!(kept.text, whole.text);
        assert_eq!(kept.cut_feeds, whole.cut_feeds);
    }
    assert_eq!(*table.counts.lock().unwrap(), [3, 3]);
    let expected = [
        (vec![300., 200., 250., 400.], [200., 400.]),
        (vec![120.], [120., 120.]),
        (vec![500., 450.], [450., 500.]),
    ];
    assert_eq!(whole.cut_feeds.len(), expected.len());
    for (feeds, (listed, range)) in whole.cut_feeds.iter().zip(expected) {
        assert_eq!(
            feeds,
            &tcp::CutFeeds {
                listed,
                more: false,
                range: Some(range),
            }
        );
    }
}

// However many feeds an operation cuts at, it lists the first few in order
// and keeps the range of them all.
#[test]
fn cut_feeds_list_a_bounded_few_and_keep_the_range() {
    let mut feeds = tcp::CutFeeds::default();
    for feed in (0..1000).map(|i| 1000. - f64::from(i % 20) * 10.) {
        feeds.add(feed);
    }
    assert_eq!(feeds.listed.len(), tcp::CutFeeds::LISTED);
    assert_eq!(feeds.listed[..3], [1000., 990., 980.]);
    assert!(feeds.more);
    assert_eq!(feeds.range, Some([810., 1000.]));
}

#[test]
fn stretches_after_an_edit_that_leaves_the_state_are_kept() {
    for (dialect, mut job, options) in jobs() {
        let post = tcp::lookup(dialect).unwrap();
        let table = Table::default();
        let run = |job: &Job| {
            let before = *table.counts.lock().unwrap();
            let kept = tcp::post_with_stretches(
                &job.request(),
                post.as_ref(),
                &options,
                None,
                Some(&table),
            )
            .unwrap();
            let fresh = tcp::post(&job.request(), post.as_ref(), &options).unwrap();
            assert_eq!(format!("{kept:?}"), format!("{fresh:?}"), "{dialect}");
            let after = *table.counts.lock().unwrap();
            [after[0] - before[0], after[1] - before[1]]
        };
        assert_eq!(run(&job), [0, 3], "{dialect}");
        assert_eq!(run(&job), [3, 0], "{dialect}");
        // A slower first cut in the first operation: the operation ends
        // on the same feed, tool, spindle and coolant.
        if let LoweredItem::Move(first) = &mut job.lowered.items[3] {
            first.feed = Feed::PerMinute(100.0);
        }
        assert_eq!(run(&job), [2, 1], "{dialect}");
        // Coolant off in the first operation is in force when the second
        // starts, which turns flood on again for the third.
        job.lowered.items[2] = LoweredItem::Event(MachineEvent::Coolant(CoolantMode::Off));
        assert_eq!(run(&job), [1, 2], "{dialect}");
        // A new name for the last operation changes its comment only.
        job.names.insert("op-2".into(), "Renamed".into());
        assert_eq!(run(&job), [2, 1], "{dialect}");
    }
}
