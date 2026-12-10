use super::*;

#[test]
fn operation_checkpoints_replay_an_edited_suffix_with_its_current_clock() {
    use crate::motion::OperationLines;
    use chipwise_dexel::stock::{ReplayCheckpoint, ReplayCheckpointStore, axes};
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Default)]
    struct Store {
        checkpoints: Mutex<BTreeMap<[u8; 32], Arc<ReplayCheckpoint>>>,
        hits: AtomicUsize,
    }
    impl ReplayCheckpointStore for Store {
        fn lookup(&self, key: &[u8; 32]) -> Option<Arc<ReplayCheckpoint>> {
            let checkpoint = self.checkpoints.lock().unwrap().get(key).cloned()?;
            self.hits.fetch_add(1, Ordering::Relaxed);
            Some(checkpoint)
        }
        fn insert(&self, key: [u8; 32], checkpoint: Arc<ReplayCheckpoint>) {
            self.checkpoints.lock().unwrap().insert(key, checkpoint);
        }
    }
    let memo = Store::default();
    let machine = Xyz::new(IDENTITY).unwrap();
    let config = MachineConfig {
        initial_machine_xyz: [1.0, 1.0, 5.0],
        initial_tool: Some(1),
        ..MachineConfig::default()
    };
    let lines = [
        OperationLines {
            first: 2,
            last: 3,
            op: 0,
            planned_feed: None,
        },
        OperationLines {
            first: 4,
            last: 6,
            op: 1,
            planned_feed: None,
        },
    ];
    let tools: Vec<_> = tools().into_values().collect();
    let settings = Settings {
        spacing: Some(0.25),
        ..Settings::default()
    };
    let part = target_with_internal_cavity();
    let run = |x, y, feed, shape, mount: Option<(&Simulation, [f64; 16])>, expected_hits| {
        let transfer =
            || mount.map(|(stock, transform)| StockTransfer::new(stock, transform).unwrap());
        let source = format!("G90 G94\nG1 Z2 F{feed}\nG1 X{x}\nG0 Y{y}\nG1 X1\nM2\n");
        let motion = decode(&source, &config, &machine, &lines, None);
        let old_hits = memo.hits.load(Ordering::Relaxed);
        let actual = simulate_with_checkpoints(
            &machine,
            &motion.moves,
            shape,
            &tools,
            Some(&part),
            settings,
            transfer(),
            None,
            &NEVER_CANCELED,
            Some(&memo),
        )
        .unwrap();
        let fresh = simulate_with_transfer(
            &machine,
            &motion.moves,
            shape,
            &tools,
            Some(&part),
            settings,
            transfer(),
        )
        .unwrap();
        assert_eq!(memo.hits.load(Ordering::Relaxed) - old_hits, expected_hits);

        let report = |s: &Simulation| {
            serde_json::to_vec(&(
                &s.summary,
                &s.regions,
                &s.collisions,
                s.removed_volume_by_line(),
            ))
            .unwrap()
        };
        assert_eq!(report(&actual), report(&fresh));
        assert_eq!(
            actual.volume(20, motion.total).bytes,
            fresh.volume(20, motion.total).bytes
        );
        for axis in 0..3 {
            let (u, v) = axes(axis);
            for slot in 0..fresh.grid().dims[u] * fresh.grid().dims[v] {
                let runs = |s: &Simulation| {
                    s.runs(axis, slot)
                        .map(|i| (i.range.low.to_bits(), i.range.high.to_bits(), i.source))
                        .collect::<Vec<_>>()
                };
                assert_eq!(runs(&actual), runs(&fresh));
            }
        }
        actual
    };
    let initial = run(5., 2., 120., SHAPE, None, 0);
    assert!(!initial.collisions.is_empty());
    let first = run(5., 3., 120., SHAPE, None, 1); // the first cut survives the edit
    let retimed = run(5., 3., 240., SHAPE, None, 2);
    let other = run(4., 3., 240., SHAPE, None, 0); // the first operation changed
    run(
        4.,
        3.,
        240.,
        StockShape::Box {
            min: [-1., 0., 0.],
            max: [6., 4., 4.],
        },
        None,
        0,
    );
    let flip = [
        -1., 0., 0., 6., 0., 1., 0., 0., 0., 0., -1., 4., 0., 0., 0., 1.,
    ];
    run(4., 2., 120., SHAPE, Some((&first, flip)), 0);
    run(4., 2., 120., SHAPE, Some((&retimed, flip)), 2); // same remounted material
    run(4., 2., 120., SHAPE, Some((&other, flip)), 0); // incoming geometry changed
    run(4., 2., 120., SHAPE, Some((&first, IDENTITY)), 0);
    let mut shifted = flip;
    shifted[3] += 0.25;
    run(4., 2., 120., SHAPE, Some((&first, shifted)), 0);
    let canceled = AtomicBool::new(true);
    assert!(
        simulate_with_checkpoints(
            &machine,
            &[],
            SHAPE,
            &tools,
            None,
            settings,
            None,
            None,
            &canceled,
            Some(&memo)
        )
        .is_err()
    );
}
