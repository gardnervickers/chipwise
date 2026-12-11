use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Blocks {
    ops: Mutex<BTreeMap<String, Arc<tcp::OperationBlocks>>>,
    reused: AtomicUsize,
}

impl tcp::BlockStore for Blocks {
    fn load(&self, op: &str) -> Option<Arc<tcp::OperationBlocks>> {
        self.ops.lock().unwrap().get(op).cloned()
    }
    fn save(&self, op: &str, value: Arc<tcp::OperationBlocks>) {
        self.ops.lock().unwrap().insert(op.to_owned(), value);
    }
    fn verified_blocks(&self, count: usize) {
        self.reused.store(count, Ordering::Relaxed);
    }
}

fn raster(profile: &str, moves: usize, edit: bool) -> Job {
    let count = 4 * moves;
    let point = |i: usize| {
        let col = i % 64;
        let row = i / 64;
        let x = if row % 2 == 0 {
            col as f64 / 4.
        } else {
            (63 - col) as f64 / 4.
        };
        [
            x,
            row as f64,
            5.0 + if edit && i == count { 0.2 } else { 0. },
            if profile == "xyz" { 0. } else { 5. },
            0.,
            0.,
        ]
    };
    let items = (0..count)
        .map(|i| {
            let mut m = movement(TcpMotion::Linear, point(i), point(i + 1));
            m.op = i / moves;
            m.source = Source {
                span: 0,
                index: i as u32,
            };
            LoweredItem::Move(m)
        })
        .collect();
    let mut job = Job::new(profile, items);
    job.lowered.ops = (0..4).map(|i| OpId(format!("raster-{i}"))).collect();
    job
}

fn compare(job: &Job, store: &Blocks) -> Posted {
    let opts = Options::default();
    let dialect = tcp::lookup("linuxcnc-tcp").unwrap();
    let expected = job.post("linuxcnc-tcp", &opts);
    let actual =
        tcp::post_with_blocks(&job.request(), dialect.as_ref(), &opts, Some(store)).unwrap();
    assert_eq!(actual.text, expected.text);
    // Includes all physical-to-lowered mappings, the independent decoder's
    // complete program, controller state, findings and timing evidence.
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    actual
}

#[test]
fn edited_blocks_preserve_text_modal_state_and_readback() {
    for profile in ["xyz", "xyza-table-tcp"] {
        let blocks = Blocks::default();
        let job = raster(profile, 4, false);
        compare(&job, &blocks);
        assert_eq!(blocks.reused.load(Ordering::Relaxed), 0);
        let mut edited = raster(profile, 4, true);
        edited
            .names
            .insert("raster-1".into(), "New operation label".into());
        for item in &mut edited.lowered.items[5..] {
            if let LoweredItem::Move(m) = item {
                m.spindle_rpm = Some(1500.);
            }
        }
        if let LoweredItem::Move(m) = &mut edited.lowered.items[7] {
            m.feed = Feed::PerMinute(110.);
        }
        edited.lowered.items.insert(
            5,
            LoweredItem::Event(MachineEvent::Spindle {
                rpm: 1500.,
                direction: SpindleDirection::Cw,
            }),
        );
        let posted = compare(&edited, &blocks);
        assert!(posted.text.contains("New operation label"));
        assert_eq!(blocks.reused.load(Ordering::Relaxed), 14);
        compare(&edited, &blocks);
        assert_eq!(blocks.reused.load(Ordering::Relaxed), 16);

        // A previously remembered valid line cannot mask an invalid feed.
        if let LoweredItem::Move(m) = &mut edited.lowered.items[7] {
            m.feed = Feed::PerMinute(-1.);
        }
        let failed = |store: Option<&dyn tcp::BlockStore>| {
            tcp::post_with_blocks(
                &edited.request(),
                tcp::lookup("linuxcnc-tcp").unwrap().as_ref(),
                &Options::default(),
                store,
            )
            .unwrap_err()
            .to_string()
        };
        assert_eq!(failed(Some(&blocks)), failed(None));
    }
}
