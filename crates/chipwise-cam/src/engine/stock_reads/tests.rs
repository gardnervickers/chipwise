//! A read log on a small block: which later stocks still give a planner the
//! answers it read, and which do not.

use chipwise_contact::DistanceSource;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Curve3, FaceId, FaceInfo, Point2, SurfaceHint};
use chipwise_stockview::{DexelSettings, DexelStock, StockBlank};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId};

use super::*;

/// A 30 x 20 x 10 mm block. The planner under test reads around X 7; the
/// other cut is at X 23.
fn block() -> DexelStock {
    DexelStock::new(
        StockBlank::Box(Aabb3 {
            min: Point3::ZERO,
            max: Point3::new(30.0, 20.0, 10.0),
        }),
        DexelSettings {
            spacing: Some(0.5),
            finish_tolerance: 0.01,
        },
    )
    .unwrap()
}

fn tools() -> ToolTable {
    let mut tools = ToolTable::new();
    tools.insert(
        ToolId("flat".into()),
        Assembly::new(
            Cutter::new(CutterShape::Flat { diameter: 4.0 }, 12.0).unwrap(),
            AssemblyGeometry {
                stickout: 14.0,
                shank_diameter: 4.0,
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

/// A slot along Y at this X, cut to Z 6.
fn slot(x: f64) -> Toolpath {
    Toolpath {
        op: OpId(format!("slot at {x}")),
        tool: ToolId("flat".into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(Point3::new(x, 4.0, 6.0), Point3::new(x, 16.0, 6.0)).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(600.0),
                tag: Default::default(),
            }],
        }],
        tolerance: Default::default(),
    }
}

fn cut(stock: &DexelStock, x: f64) -> DexelStock {
    stock
        .commit(&slot(x), &tools(), CommitOptions::default())
        .unwrap()
}

fn near() -> Aabb2 {
    Aabb2 {
        min: Point2::new(3.0, 2.0),
        max: Point2::new(11.0, 18.0),
    }
}

fn level(z: f64) -> PlaneFrame {
    PlaneFrame::from_axes(Point3::new(0.0, 0.0, z), Unit3::X, Unit3::Y, 1e-10).unwrap()
}

/// What `read` asked of `stock`, as a log to hold against other stocks.
fn log(stock: &DexelStock, read: impl FnOnce(&dyn StockView)) -> Option<ReadLog> {
    let reads = Reads::new();
    read(&Recorder::new(stock, &reads));
    reads.finish()
}

#[test]
fn local_reads_hold_until_a_cut_reaches_them() {
    let blank = block();
    let log = log(&blank, |stock| {
        stock.occupied(Point3::new(7.0, 10.0, 8.0)).unwrap();
        stock.section(&level(8.0), Some(near()), 0.25).unwrap();
        stock
            .section_above(&level(7.0), Some(near()), 0.25)
            .unwrap();
        stock
            .heightfield(&level(0.0), Grid2::from_pitch(near(), 0.5).unwrap())
            .unwrap();
        let corner = Aabb3 {
            min: Point3::new(6.0, 9.0, 7.0),
            max: Point3::new(8.0, 11.0, 9.0),
        };
        stock.probe(&Region::Box(corner), 0.0);
        stock.sampling_error();
    })
    .expect("every question can be asked again");
    assert!(log.holds(&blank));
    assert!(log.holds(&cut(&blank, 23.0)), "a cut elsewhere");
    assert!(!log.holds(&cut(&blank, 7.0)), "a cut through what was read");
    // The cuts in either order: the far one alone still holds.
    assert!(!log.holds(&cut(&cut(&blank, 23.0), 7.0)));
}

#[test]
fn a_whole_stock_read_is_lost_to_any_cut_through_it() {
    let blank = block();
    let log = log(&blank, |stock| {
        stock.section(&level(8.0), None, 0.25).unwrap();
    })
    .unwrap();
    assert!(log.holds(&blank));
    assert!(!log.holds(&cut(&blank, 23.0)));
    // Below every cut the section is the same.
    let below = self::log(&blank, |stock| {
        stock.section(&level(3.0), None, 0.25).unwrap();
    })
    .unwrap();
    assert!(below.holds(&cut(&blank, 23.0)));
}

#[test]
fn clearance_reads_hold_until_the_surface_they_met_moves() {
    let blank = block();
    let above = Point3::new(7.0, 10.0, 10.5);
    let log = log(&blank, |stock| {
        // The recorder logs what is asked of the scenes' stock source.
        let scenes = stock.clearance_scenes(ContactBackend::Scalar).unwrap();
        assert!(!scenes.source.contains(above));
        scenes.source.nearest_boundary(above).unwrap();
        scenes.source.outside_radius(above, 0.25);
    })
    .unwrap();
    assert!(log.holds(&blank));
    assert!(
        log.holds(&cut(&blank, 23.0)),
        "the top under the probe is untouched"
    );
    assert!(
        !log.holds(&cut(&blank, 7.0)),
        "the top under the probe is cut away"
    );
}

#[test]
fn a_trial_commit_is_replayed_with_what_was_asked_of_its_result() {
    let blank = block();
    let log = log(&blank, |stock| {
        let after = stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap();
        assert!(after.last_commit().unwrap().removed_mm3 > 0.0);
        assert!(!after.occupied(Point3::new(7.0, 10.0, 8.0)).unwrap().inside);
    })
    .unwrap();
    assert!(log.holds(&blank));
    // The same trial cut removes the same stock beside a cut elsewhere.
    assert!(log.holds(&cut(&blank, 23.0)));
    // Where the slot is already cut, the trial removes nothing.
    assert!(!log.holds(&cut(&blank, 7.0)));
}

#[test]
fn a_trial_commit_answers_whether_it_removed_material_not_how_much() {
    let blank = block();
    let log = log(&blank, |stock| {
        let after = stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap();
        assert!(after.last_commit().unwrap().removed_mm3 > 0.0);
    })
    .unwrap();
    // A slot at X 10 takes part of what the trial at X 7 would remove.
    let overlapped = cut(&blank, 10.0);
    let removed = |stock: &DexelStock| {
        stock
            .commit(&slot(7.0), &tools(), CommitOptions::default())
            .unwrap()
            .last_commit()
            .unwrap()
            .removed_mm3
    };
    assert!(removed(&overlapped) > 0.0);
    assert!(removed(&overlapped) < removed(&blank));
    assert!(log.holds(&overlapped));
}

#[test]
fn a_read_that_cannot_be_asked_again_keeps_no_log() {
    let blank = block();
    let part = TriMesh::new(
        vec![Point3::ZERO, Point3::X, Point3::Y],
        vec![[0, 1, 2]],
        vec![FaceId(0)],
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap();
    let opaque = log(&blank, |stock| {
        stock.occupied(Point3::new(7.0, 10.0, 8.0)).unwrap();
        let _ = stock.rest_regions_in(
            &part,
            0.1,
            Aabb3 {
                min: Point3::ZERO,
                max: Point3::splat(1.0),
            },
        );
    });
    assert!(opaque.is_none());
}
