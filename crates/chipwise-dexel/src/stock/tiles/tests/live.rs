use super::*;
use crate::stock::{
    MachineMoves, MoveClock, MoveRecord, MoveSource, StockTransfer, SweepCompiler, SweepError,
    SweepSpan,
};

#[derive(Default)]
struct Slot {
    live: LiveSweep,
    lookups: AtomicUsize,
    cancel_at_proof: AtomicBool,
    canceled: AtomicBool,
}
impl ReplayTileStore for Slot {
    fn live_sweep(&self) -> Option<&LiveSweep> {
        if self.cancel_at_proof.load(Ordering::Relaxed) {
            self.canceled.store(true, Ordering::Relaxed);
        }
        Some(&self.live)
    }
    fn lookup(&self, _: &[u8; 32]) -> Option<Arc<ReplayTile>> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        None
    }
    fn insert(&self, _: [u8; 32], _: Arc<ReplayTile>) {}
}
type Output = (SweptStock, Vec<Collision>);
fn sweep(
    store: Option<&Slot>,
    moves: &[PoseMove],
    source: &StockSource<'_>,
    spacing: f64,
) -> Result<Output, SweepError> {
    sweep_input_remembering(
        ReplayInput::Poses(moves, &tools()),
        match source {
            StockSource::Shape(s) => StockSource::Shape(*s),
            StockSource::Transferred(t) => StockSource::Transferred(t.clone()),
            StockSource::Mesh(m) => StockSource::Mesh(m),
        },
        Settings {
            spacing: Some(spacing),
            ..Settings::default()
        },
        store.map_or(&NEVER_CANCELED, |slot| &slot.canceled),
        store.map(|slot| slot as &dyn ReplayTileStore),
    )
}

#[derive(Clone, Copy)]
struct MachineClock {
    duration: f64,
    split: f64,
    provenance: u32,
    contact: bool,
    noncutting_feed: bool,
}

impl MoveClock for MachineClock {
    fn time_at(&self, _: usize, fraction: f64) -> f64 {
        self.duration * fraction * fraction
    }
}

impl MachineMoves for MachineClock {
    fn records(&self) -> Vec<MoveRecord> {
        vec![MoveRecord {
            op: Some(0),
            line: 42,
            source: Some(MoveSource {
                span: self.provenance,
                index: 0,
            }),
            noncutting_feed: self.noncutting_feed,
        }]
    }

    fn compile(&self, sweeps: &mut SweepCompiler<'_>, _: &AtomicBool) -> Result<(), SweepError> {
        let pose = |x| Pose {
            tip: [x, 1., 3.7],
            axis: [0., 0., 1.],
        };
        for (from, to, fractions) in [(-1., 4., [0., self.split]), (4., 9., [self.split, 1.])] {
            sweeps.span(
                0,
                SweepSpan {
                    motion: 0,
                    line: 42,
                    rapid: self.contact,
                    rotary: false,
                    fractions,
                    from: pose(from),
                    to: pose(to),
                },
            )?;
        }
        Ok(())
    }

    fn clock(&self) -> Arc<dyn MoveClock> {
        Arc::new(*self)
    }
}

#[test]
fn nonlinear_clock_rebinds_but_chord_fractions_and_source_cannot_change() {
    let slot = Slot::default();
    let original = MachineClock {
        duration: 8.,
        split: 0.5,
        provenance: 0,
        contact: false,
        noncutting_feed: false,
    };
    let run = |program: MachineClock, diameter: f64, hit: bool| {
        let tool = [Tool::from_shape(1, CutterShape::Flat { diameter }, 1., 5., 1.8, &[]).unwrap()];
        let simulate = |store| {
            sweep_input_remembering(
                ReplayInput::Machine(&program, &tool),
                StockSource::Shape(SHAPE),
                Settings {
                    spacing: Some(0.1),
                    ..Settings::default()
                },
                &NEVER_CANCELED,
                store,
            )
            .unwrap()
        };
        let output = simulate(Some(&slot));
        assert_eq!(slot.lookups.swap(0, Ordering::Relaxed) == 0, hit);
        let fresh = simulate(None);
        assert_eq!(report(&output), report(&fresh));
        assert_eq!(output.0.end_time(), program.duration);
        for t in [0., 0.5, 1., 2., 3., 5., 10., 30.] {
            assert_eq!(engaged(&output.0, t), engaged(&fresh.0, t));
            let p = [4., 1., 3.85];
            assert_eq!(output.0.contains(p, t), fresh.0.contains(p, t));
        }
        output
    };
    let first = run(original, 1., false);
    let slower = MachineClock {
        duration: 40.,
        ..original
    };
    let hit = run(slower, 1., true);
    assert!(!engaged(&first.0, 3.));
    assert!(engaged(&hit.0, 3.));
    let stretched = MachineClock {
        split: 0.25,
        ..slower
    };
    let miss = run(stretched, 1., false);
    assert!(!engaged(&miss.0, 3.));
    let attributed = MachineClock {
        provenance: 9,
        ..stretched
    };
    let changed_source = run(attributed, 1., false);
    let wider = run(attributed, 1.5, false);
    assert_eq!(report(&miss), report(&changed_source));
    assert_ne!(report(&miss), report(&wider));
}

#[test]
fn kept_contact_uses_current_command_and_clock() {
    let rapid = MachineClock {
        duration: 8.,
        split: 0.5,
        provenance: 0,
        contact: true,
        noncutting_feed: false,
    };
    let fed = MachineClock {
        duration: 40.,
        noncutting_feed: true,
        ..rapid
    };
    let tool = [Tool::from_shape(1, CutterShape::Flat { diameter: 1. }, 1., 5., 1.8, &[]).unwrap()];
    let store = Store::default();
    let run = |program: MachineClock, store: Option<&dyn ReplayTileStore>| {
        sweep_input_remembering(
            ReplayInput::Machine(&program, &tool),
            StockSource::Shape(SHAPE),
            Settings {
                spacing: Some(0.1),
                ..Settings::default()
            },
            &NEVER_CANCELED,
            store,
        )
        .unwrap()
    };
    let first = run(rapid, Some(&store));
    assert!(!first.1.is_empty());
    assert!(first.1.iter().all(|hit| !hit.noncutting_feed));
    store.take();
    let edited = run(fed, Some(&store));
    let (hits, misses) = store.take();
    assert!(hits > 0 && misses == 0);
    assert!(edited.1.iter().all(|hit| hit.noncutting_feed));
    assert!(edited.1[0].t > first.1[0].t);
    assert_eq!(report(&edited), report(&run(fed, None)));
}

#[test]
fn upgraded_reader_survives_an_incompatible_publication() {
    let slot = Slot::default();
    let face = moves(INITIAL);
    let first = run(&slot, &face[..2], StockSource::Shape(SHAPE), false);
    let acquired = run(&slot, &face[..2], StockSource::Shape(SHAPE), true);
    drop(first);

    let deeper = moves(Program {
        face_z: 3.5,
        ..INITIAL
    });
    let other = run(&slot, &deeper[..2], StockSource::Shape(SHAPE), false);
    let fresh = sweep(None, &face[..2], &StockSource::Shape(SHAPE), 0.1).unwrap();
    assert_eq!(report(&acquired), report(&fresh));
    assert_ne!(report(&acquired), report(&other));
    assert!(acquired.0.contains([4., 1., 3.6], 2.));
    assert!(!other.0.contains([4., 1., 3.6], 2.));
    let _ = run(&slot, &deeper[..2], StockSource::Shape(SHAPE), true);
}

fn run(store: &Slot, moves: &[PoseMove], source: StockSource<'_>, hit: bool) -> Output {
    let output = sweep(Some(store), moves, &source, 0.1).unwrap();
    assert_eq!(store.lookups.swap(0, Ordering::Relaxed) == 0, hit);
    let fresh = sweep(None, moves, &source, 0.1).unwrap();
    assert!(report(&output) == report(&fresh));
    assert_eq!(output.0.end_time(), fresh.0.end_time());
    for t in [0., 0.5, 1., 2., 3., 5.] {
        let p = [4., 1., 3.85];
        assert_eq!(output.0.contains(p, t), fresh.0.contains(p, t));
        assert_eq!(engaged(&output.0, t), engaged(&fresh.0, t));
    }
    output
}
fn engaged(stock: &SweptStock, t: f64) -> bool {
    stock
        .engagement_index()
        .contains_before_contact([4., 1., 3.85], t, 99)
}

#[test]
fn retimed_grid_uses_current_engagement_and_expires_with_its_readers() {
    let slot = Slot::default();
    let first = run(
        &slot,
        &moves(INITIAL)[..2],
        StockSource::Shape(SHAPE),
        false,
    );
    let slower = moves(Program {
        face_seconds: 6.,
        ..INITIAL
    });
    let next = run(&slot, &slower[..2], StockSource::Shape(SHAPE), true);
    assert!(!engaged(&first.0, 1.));
    assert!(engaged(&next.0, 1.));
    assert_ne!(
        first.0.contains([4., 1., 3.85], 1.),
        next.0.contains([4., 1., 3.85], 1.)
    );
    drop(first);
    let _ = run(&slot, &slower[..2], StockSource::Shape(SHAPE), true);
    drop(next);
    let _ = run(&slot, &slower[..2], StockSource::Shape(SHAPE), false);
}

#[test]
fn attribution_order_and_contacts_do_not_reuse_a_live_grid() {
    let slot = Slot::default();
    let mut face = moves(INITIAL)[..2].to_vec();
    let _first = run(&slot, &face, StockSource::Shape(SHAPE), false);
    face[0].line += 50;
    let _line = run(&slot, &face, StockSource::Shape(SHAPE), false);
    face[0].op = Some(7);
    let _op = run(&slot, &face, StockSource::Shape(SHAPE), false);
    // Swap cuts without reordering the clock. Even identical final
    // material must not leave removal sources bound to the old order.
    face.swap(0, 1);
    for (i, movement) in face.iter_mut().enumerate() {
        movement.t0 = i as f64;
        movement.t1 = (i + 1) as f64;
    }
    let _order = run(&slot, &face, StockSource::Shape(SHAPE), false);
    face[0].rapid = true;
    let collision = run(&slot, &face, StockSource::Shape(SHAPE), false);
    assert!(!collision.1.is_empty());
    let _ = run(&slot, &face, StockSource::Shape(SHAPE), false);
}

#[test]
fn contact_below_reporting_threshold_is_not_admitted() {
    let slot = Slot::default();
    let mut grazes = moves(Program {
        face_z: 3.9995,
        ..INITIAL
    });
    grazes[0].rapid = true;
    let previous = run(&slot, &grazes[..1], StockSource::Shape(SHAPE), false);
    assert!(previous.1.is_empty());
    assert!(previous.0.rays[2].iter().any(|ray| {
        ray.intervals.iter().any(|run| {
            run.source != crate::stock::UNCUT && previous.0.sweeps[run.source as usize].collision
        })
    }));
    let _ = run(&slot, &grazes[..1], StockSource::Shape(SHAPE), false);
}

#[test]
fn remount_consumes_the_current_transfer_and_preserves_its_name() {
    let slot = Slot::default();
    let base = run(
        &slot,
        &moves(INITIAL)[..2],
        StockSource::Shape(SHAPE),
        false,
    );
    let slower = moves(Program {
        face_seconds: 4.,
        ..INITIAL
    });
    let retimed = run(&slot, &slower[..2], StockSource::Shape(SHAPE), true);
    let (named_fresh, _) = sweep_input_remembering(
        ReplayInput::Poses(&slower[..2], &tools()),
        StockSource::Shape(SHAPE),
        Settings {
            spacing: Some(0.1),
            ..Settings::default()
        },
        &NEVER_CANCELED,
        Some(&Store::default()),
    )
    .unwrap();
    let warm_names = retimed.0.replay_geometry.as_ref().unwrap();
    let fresh_names = named_fresh.replay_geometry.as_ref().unwrap();
    assert_eq!(warm_names.whole, fresh_names.whole);
    assert_eq!(warm_names.order, fresh_names.order);
    let id = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let turn = [
        -1., 0., 0., 8., 0., -1., 0., 6., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let first_mount = StockTransfer::new(&base.0, id).unwrap();
    let new_clock = StockTransfer::new(&retimed.0, id).unwrap();
    assert!(first_mount.replay_key().is_some());
    assert_eq!(first_mount.replay_key(), new_clock.replay_key());
    assert_ne!(
        first_mount.replay_key(),
        StockTransfer::new(&retimed.0, turn).unwrap().replay_key()
    );
    let next = Slot::default();
    let transfer = |stock: &SweptStock, frame, hit| {
        run(
            &next,
            &[],
            StockSource::Transferred(StockTransfer::new(stock, frame).unwrap()),
            hit,
        )
    };
    let previous = transfer(&base.0, id, false);
    let _same = transfer(&retimed.0, id, true);
    let changed = transfer(&retimed.0, turn, false);
    assert_ne!(
        previous.0.contains([4., 1., 3.85], 0.),
        changed.0.contains([4., 1., 3.85], 0.)
    );
    let edited = run(
        &slot,
        &moves(Program {
            face_z: 3.5,
            ..INITIAL
        })[..2],
        StockSource::Shape(SHAPE),
        false,
    );
    // Mounting is unchanged from the latest revision, but incoming material
    // changed at the same lattice and bounds. Probe at the rotated track.
    let changed_blank = transfer(&edited.0, turn, false);
    assert_ne!(
        changed.0.contains([4., 5., 3.6], 0.),
        changed_blank.0.contains([4., 5., 3.6], 0.)
    );
}

#[test]
fn stop_during_proof_preserves_previous_completed_grid() {
    let slot = Slot::default();
    let face = &moves(INITIAL)[..2];
    let source = StockSource::Shape(SHAPE);
    let previous = run(&slot, face, StockSource::Shape(SHAPE), false);
    slot.cancel_at_proof.store(true, Ordering::Relaxed);
    // Stop in the key computation on both an otherwise reusable grid and
    // a different grid. No ray lookup or weak publication may occur.
    for spacing in [0.1, 0.15] {
        slot.canceled.store(false, Ordering::Relaxed);
        let Err(error) = sweep(Some(&slot), face, &source, spacing) else {
            panic!("proof accepted a canceled request");
        };
        assert_eq!(error.message, "Stock simulation canceled");
        assert_eq!(slot.lookups.load(Ordering::Relaxed), 0);
    }
    slot.cancel_at_proof.store(false, Ordering::Relaxed);
    slot.canceled.store(false, Ordering::Relaxed);
    let retry = run(&slot, face, StockSource::Shape(SHAPE), true);
    assert_eq!(report(&previous), report(&retry));
    let other = sweep(Some(&slot), face, &source, 0.15).unwrap();
    let fresh = sweep(None, face, &source, 0.15).unwrap();
    assert_ne!(report(&retry), report(&other));
    assert_eq!(report(&other), report(&fresh));
    assert!(slot.lookups.load(Ordering::Relaxed) > 0);

    let empty = Slot::default();
    let _snapshot = run(&empty, &[], StockSource::Shape(SHAPE), false);
    empty.cancel_at_proof.store(true, Ordering::Relaxed);
    let Err(error) = sweep(Some(&empty), &[], &source, 0.1) else {
        panic!("empty proof accepted a canceled request");
    };
    assert_eq!(error.message, "Stock simulation canceled");
    assert_eq!(empty.lookups.load(Ordering::Relaxed), 0);
}
