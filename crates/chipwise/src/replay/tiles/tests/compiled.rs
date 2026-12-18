use super::*;
use chipwise_cutter::CutterShape;
use chipwise_dexel::{stock::*, tool::Tool};
use chipwise_geom::array::Pose;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy)]
struct Path {
    first: usize,
    count: usize,
    seconds: f64,
    expect_hit: bool,
}

impl MoveClock for Path {
    fn time_at(&self, index: usize, fraction: f64) -> f64 {
        self.seconds * (index as f64 + fraction)
    }
}

impl MachineMoves for Path {
    fn records(&self) -> Vec<MoveRecord> {
        (0..self.first + self.count.div_ceil(60_000))
            .map(|i| MoveRecord {
                line: i + 10,
                op: Some(i),
                source: None,
                noncutting_feed: false,
            })
            .collect()
    }
    fn clock(&self) -> Arc<dyn MoveClock> {
        Arc::new(*self)
    }
    fn compile(&self, c: &mut SweepCompiler<'_>, _: &AtomicBool) -> Result<(), SweepError> {
        c.toolpath(
            self.first,
            || {
                let mut bytes = [0; 32];
                bytes[..8].copy_from_slice(&(self.count as u64).to_le_bytes());
                Some(bytes)
            },
            |c| {
                assert!(!self.expect_hit);
                let pose = |x| Pose {
                    tip: [x, 0.5, 0.0],
                    axis: [0., 0., 1.],
                };
                for i in 0..self.count {
                    let f = |n: usize| n as f64 / self.count as f64;
                    let motion = self.first + i / 60_000;
                    let fraction = |n: usize| n as f64 / self.count.min(60_000) as f64;
                    let j = i % 60_000;
                    c.layer_span(
                        0,
                        0,
                        SweepSpan {
                            motion,
                            line: 10 + motion,
                            rapid: false,
                            rotary: false,
                            fractions: [fraction(j), fraction(j + 1)],
                            from: pose(f(i)),
                            to: pose(f(i + 1)),
                        },
                    )?;
                }
                Ok(())
            },
        )
    }
}

#[test]
fn packed_path_rebinds_current_motion_and_yields_to_ordinary_paths() {
    if !reuse_enabled() {
        return;
    }
    let tools = [Tool::from_shape(1, CutterShape::Flat { diameter: 1. }, 2., 6., 2., &[]).unwrap()];
    let tiles = Tiles::default();
    let run = |program: Path, store: Option<&Tiles>| {
        let (s, contacts) = sweep_input_remembering(
            ReplayInput::Machine(&program, &tools),
            StockSource::Shape(StockShape::Box {
                min: [0.; 3],
                max: [1.; 3],
            }),
            Settings {
                spacing: Some(1.),
                ..Settings::default()
            },
            &NEVER_CANCELED,
            store.map(|s| s as &dyn ReplayTileStore),
        )
        .unwrap();
        assert!(contacts.is_empty());
        let event = s.removal(0);
        assert_eq!(event.move_index(), program.first);
        assert_eq!(event.line(), program.first + 10);
        assert_eq!(event.op(), Some(program.first));
        (
            s.remaining_mm3().to_bits(),
            event.time_at([0.5; 3]).to_bits(),
            s.end_time().to_bits(),
        )
    };
    let ordinary = Path {
        first: 0,
        count: 1,
        seconds: 2.,
        expect_hit: false,
    };
    run(ordinary, Some(&tiles));
    let long = Path {
        count: 180_000,
        ..ordinary
    };
    let original = run(long, Some(&tiles));
    let edited = Path {
        first: 3,
        seconds: 5.,
        ..long
    };
    let warm = run(
        Path {
            expect_hit: true,
            ..edited
        },
        Some(&tiles),
    );
    assert_ne!(warm.1, original.1);
    assert_eq!(warm, run(edited, None));

    let store = tiles.compiled.0.lock().unwrap();
    let find = |packed| {
        store
            .entries
            .values()
            .find(|(p, _, _)| p.is_opportunistic() == packed)
            .unwrap()
            .0
            .clone()
    };
    let (small, big) = (find(false), find(true));
    drop(store);
    let bytes = small.estimated_bytes();
    let memo = Kept::new(2 * bytes + big.estimated_bytes());
    let put = |key, p| CompiledStore::insert(&memo, [key; 32], p);
    put(1, small.clone());
    put(2, small.clone());
    put(3, big.clone());
    assert!(memo.lookup(&[1; 32]).is_some());
    assert!(memo.lookup(&[3; 32]).is_some());
    put(4, small.clone());
    assert!(memo.lookup(&[3; 32]).is_none());
    put(3, big);
    assert!(memo.lookup(&[3; 32]).is_none());
    let mut locked = memo.0.lock().unwrap();
    assert_eq!(locked.bytes, 3 * bytes);
    locked.max_bytes = 3 * bytes;
    drop(locked);
    put(5, small);
    assert!(memo.lookup(&[2; 32]).is_none());
    assert!(memo.lookup(&[1; 32]).is_some());
}
