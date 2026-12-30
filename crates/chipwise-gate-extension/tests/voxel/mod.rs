//! `VoxelStock`, a stock model written outside the core, and the checks
//! that it is one. The model is in its own file so that another crate's
//! tests can plan a job on it.

mod model;

use std::sync::Arc;

use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
use chipwise_stockview::{
    CommitOptions, Component, DexelStock, StockBlank, StockSnapshot, StockView, ToolTable,
    Toolpath, conformance,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId};

pub use model::*;

fn blank() -> Aabb3 {
    Aabb3 {
        min: Point3::ZERO,
        max: Point3::new(24.0, 16.0, 10.0),
    }
}

#[test]
fn a_voxel_stock_written_outside_the_core_conforms() {
    for pitch in [0.5, 0.25] {
        let report = conformance::check(Arc::new(VoxelStock::new(blank(), pitch)), blank());
        assert_eq!(report.violations, Vec::<String>::new(), "pitch {pitch}");
        assert_eq!(report.commit_error, None);
        assert!(report.known_clear > 50, "{report:?}");
        assert!(report.resolve_rate() > 0.9, "{report:?}");
    }
}

#[test]
fn conformance_catches_a_stock_that_certifies_what_it_holds() {
    let stock = VoxelStock::with_fault(blank(), 0.5, Fault::CertifiesEverything);
    let report = conformance::check(Arc::new(stock), blank());
    assert!(
        report
            .violations
            .iter()
            .any(|violation| violation.contains("proved clear but holds")),
        "{report:?}"
    );
}

#[test]
fn conformance_catches_a_commit_that_removes_nothing() {
    let stock = VoxelStock::with_fault(blank(), 0.5, Fault::ForgetsCuts);
    let report = conformance::check(Arc::new(stock), blank());
    assert!(
        report
            .violations
            .iter()
            .any(|violation| violation.contains("inside the cutter's sweep")),
        "{report:?}"
    );
}

#[test]
fn conformance_catches_a_commit_that_removes_too_much() {
    let stock = VoxelStock::with_fault(blank(), 0.5, Fault::CutsTooWide);
    let report = conformance::check(Arc::new(stock), blank());
    assert!(
        report
            .violations
            .iter()
            .any(|violation| violation.contains("outside the cutter's sweep")),
        "{report:?}"
    );
}

#[test]
fn a_voxel_stock_conforms_as_a_snapshot() {
    let report = conformance::check_snapshot(Arc::new(VoxelStock::new(blank(), 0.5)), blank());
    assert_eq!(report.violations, Vec::<String>::new());
    assert_eq!(report.commit_error, None);
}

#[test]
fn conformance_catches_a_commit_that_hides_its_contacts() {
    let stock = VoxelStock::with_fault(blank(), 0.5, Fault::HidesContacts);
    let report = conformance::check_snapshot(Arc::new(stock), blank());
    assert_eq!(
        report.violations,
        ["a rapid through the uncut blank reported no contact"]
    );
}

#[test]
fn conformance_catches_a_fingerprint_that_ignores_the_material() {
    let stock = VoxelStock::with_fault(blank(), 0.5, Fault::OneFingerprint);
    let report = conformance::check_snapshot(Arc::new(stock), blank());
    assert_eq!(
        report.violations,
        ["a cut that removed stock kept the material fingerprint"]
    );
}

/// A 6 mm flat endmill with 8 mm of flute.
fn endmill() -> ToolTable {
    let mut tools = ToolTable::new();
    tools.insert(
        ToolId("flat".into()),
        Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 6.0 }, 8.0).unwrap(),
            AssemblyGeometry {
                stickout: 20.0,
                shank_diameter: 6.0,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap(),
    );
    tools
}

fn line(from: Point3, to: Point3, kind: MoveKind) -> Move {
    Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed: match kind {
            MoveKind::Rapid => Feed::Rapid,
            _ => Feed::PerMinute(600.0),
        },
        tag: Default::default(),
    }
}

fn path(name: &str, moves: Vec<Move>) -> Toolpath {
    Toolpath {
        op: OpId(name.into()),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        }],
        tolerance: Default::default(),
    }
}

/// An application keeps the voxel stock as it keeps the built-in one: it
/// commits a toolpath and gets the next snapshot, or the contacts that
/// refuse the toolpath, placed on the toolpath's own items.
#[test]
fn an_application_can_keep_a_voxel_stock_for_a_job() {
    let stock: Arc<dyn StockSnapshot> = Arc::new(VoxelStock::new(blank(), 0.5));
    // It promises no identity, so an application never reuses it from a cache.
    assert_eq!(stock.material_fingerprint(), None);
    assert!(stock.estimated_bytes() >= 48 * 32 * 20);
    assert!(DexelStock::behind(stock.as_ref()).is_none());

    let slot = path(
        "slot",
        vec![line(
            Point3::new(-5.0, 8.0, 8.0),
            Point3::new(29.0, 8.0, 8.0),
            MoveKind::Cut,
        )],
    );
    let (cut, contacts) = stock
        .commit_with_contacts(&slot, &endmill(), CommitOptions::default())
        .unwrap();
    assert!(contacts.is_empty(), "{contacts:?}");
    let voxels = |stock: &Arc<dyn StockSnapshot>| {
        stock
            .as_any()
            .downcast_ref::<VoxelStock>()
            .expect("a voxel stock commits to a voxel stock")
            .cells_left()
    };
    assert!(voxels(&cut) < voxels(&stock));
    assert!(!cut.occupied(Point3::new(12.0, 8.0, 9.0)).unwrap().inside);
    assert!(cut.occupied(Point3::new(12.0, 8.0, 7.0)).unwrap().inside);
    // The snapshot it was cut from is unchanged.
    assert!(stock.occupied(Point3::new(12.0, 8.0, 9.0)).unwrap().inside);
    assert_eq!(voxels(&cut.fresh_view()), voxels(&cut));

    // A rapid along the slot and on into the uncut end of it.
    let crash = path(
        "crash",
        vec![
            line(
                Point3::new(-5.0, 8.0, 8.0),
                Point3::new(12.0, 8.0, 8.0),
                MoveKind::Rapid,
            ),
            line(
                Point3::new(12.0, 8.0, 8.0),
                Point3::new(12.0, 13.0, 8.0),
                MoveKind::Rapid,
            ),
        ],
    );
    let (_, contacts) = cut
        .commit_with_contacts(&crash, &endmill(), CommitOptions::default())
        .unwrap();
    let [contact] = contacts.as_slice() else {
        panic!("one contact, on the move that leaves the slot: {contacts:?}");
    };
    assert_eq!((contact.span, contact.item), (0, 1));
    assert_eq!(contact.kind, MoveKind::Rapid);
    assert_eq!(contact.component, Component::Cutter);
    assert!((0.0..=1.0).contains(&contact.fraction), "{contact:?}");
    assert!(
        (contact.tip.x - 12.0).abs() < 1e-9 && contact.tip.y > 8.0,
        "{contact:?}"
    );

    // It hands nothing on from an audit, and takes nothing from another
    // model's audited stock: its commit is its own.
    assert!(cut.handoff().is_none());
    let dexels = DexelStock::new(StockBlank::Box(blank()), Default::default()).unwrap();
    let audited = StockView::handoff(&dexels).unwrap();
    let (taken, contacts) = stock
        .commit_audited(&slot, &endmill(), CommitOptions::default(), None, &audited)
        .unwrap();
    assert!(contacts.is_empty(), "{contacts:?}");
    assert_eq!(voxels(&taken), voxels(&cut));
}

#[test]
fn equal_size_voxel_branches_keep_separate_histories_and_drop_incomplete_ones() {
    use chipwise_stockview::{
        motion::StockMotion,
        proof::{Bounds, Budget, Class, Reason, Stop},
    };
    let stock = VoxelStock::new(blank(), 0.5);
    let slot = |y| {
        path(
            "slot",
            vec![line(
                Point3::new(-5., y, 8.),
                Point3::new(29., y, 8.),
                MoveKind::Cut,
            )],
        )
    };
    let tools = endmill();
    let cut = |stock: &dyn StockSnapshot, path: &Toolpath| {
        stock
            .commit_with_contacts(path, &tools, CommitOptions::default())
            .unwrap()
            .0
    };
    let a = cut(&stock, &slot(4.));
    let b = cut(&stock, &slot(12.));
    let query = |stock: &dyn StockView| {
        let proof = stock.continuous_stock().unwrap();
        let region = Bounds {
            min: [11., 3., 8.5],
            max: [13., 5., 9.5],
        };
        let class = proof
            .classify(region, &mut Budget::new(10_000, 1 << 20, &|| false))
            .unwrap();
        (class, proof.fingerprint().unwrap())
    };
    let left = query(a.as_ref());
    assert_eq!(left.0, Class::Air);
    assert_eq!(query(&stock).0, Class::Solid);
    assert_eq!(query(b.as_ref()).0, Class::Solid);
    assert_ne!(left.1, query(b.as_ref()).1);
    assert_eq!(left, query(a.fresh_view().as_ref()));
    assert_eq!(
        left,
        query(cut(&VoxelStock::new(blank(), 0.25), &slot(4.)).as_ref())
    );

    let native = DexelStock::new(StockBlank::Box(blank()), Default::default()).unwrap();
    assert_eq!(left, query(cut(&native, &slot(4.)).as_ref()));

    // A controller offset with no bound admits a nominal voxel update only.
    let mut shifted = slot(12.);
    let Span::ConstantAxis { moves, .. } = &mut shifted.spans[0] else {
        unreachable!()
    };
    moves[0].tag.compensation = chipwise_toolpath::CompensationSide::Left;
    let sampled = cut(a.as_ref(), &shifted);
    assert!(!sampled.occupied(Point3::new(12., 12., 9.)).unwrap().inside);
    assert!(sampled.continuous_stock().is_none());
    assert!(matches!(
        StockMotion::new(sampled.as_ref(), tools.get(&shifted.tool).unwrap()),
        Err(Stop::Unknown(Reason::History))
    ));
    // A later known cut cannot fill the gap. The original fork remains usable.
    assert!(
        cut(sampled.as_ref(), &slot(8.))
            .continuous_stock()
            .is_none()
    );
    assert_eq!(left, query(a.as_ref()));
}

#[test]
fn a_stopped_external_commit_cannot_publish_a_partial_history() {
    use chipwise_stockview::{
        lowered_with_history,
        proof::{Budget, Reason, Stop},
    };
    let stock = VoxelStock::new(blank(), 0.5);
    let tools = endmill();
    let job = path(
        "slot",
        (0..24)
            .map(|i| {
                line(
                    Point3::new(i as f64, 8., 8.),
                    Point3::new((i + 1) as f64, 8., 8.),
                    MoveKind::Cut,
                )
            })
            .collect(),
    );
    let run = |budget: &mut Budget<'_>| {
        lowered_with_history(
            &stock,
            &job,
            &tools,
            CommitOptions::default(),
            0.,
            None,
            budget,
        )
        .unwrap()
        .1
    };
    let mut budget = Budget::new(100_000, 1 << 20, &|| false);
    let expected = run(&mut budget).unwrap();
    let mut short = Budget::new(budget.stats().work - 1, 1 << 20, &|| false);
    assert!(matches!(run(&mut short), Err(Stop::Unknown(Reason::Work))));
    let polls = std::cell::Cell::new(0);
    let stop = || {
        polls.set(polls.get() + 1);
        polls.get() > 16
    };
    assert!(matches!(
        run(&mut Budget::new(100_000, 1 << 20, &stop)),
        Err(Stop::Canceled)
    ));
    let retry = run(&mut Budget::new(100_000, 1 << 20, &|| false)).unwrap();
    assert_eq!(
        expected.fingerprint().unwrap(),
        retry.fingerprint().unwrap()
    );
    assert_ne!(
        retry.fingerprint(),
        stock.continuous_stock().unwrap().fingerprint()
    );
}
