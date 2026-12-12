//! A flat finish with its tool direction picked from a face (#278), on the
//! split-slot coupon of `cam/fixtures/coupons/make_coupons.py`: a 40 x 24 x 20
//! block (X ±20, Y ±12, Z 0..20) split from the top by a slot 10 wide and 12
//! deep along X, like bearing-block.step's. Its slot walls face each other as
//! the bearing block's faces 4 and 6 do.

#[path = "support/coupon.rs"]
mod coupon;
#[path = "support/wavefront.rs"]
mod wavefront;

use chipwise_cam::{Job, Operation, OperationTargets, Part, Stock, Workholding, spec::OpKind};
use chipwise_geom::Vec3;
use chipwise_toolpath::{MoveKind, Span};
use coupon::{Coupon, outcome};
use serde_json::{Value, json};

const SPLIT_SLOT: &[u8] = include_bytes!("../../../cam/fixtures/coupons/split-slot.step");

/// The coupon on a table-table AC machine with nothing holding it, in a
/// blank 0.3 mm over its sides and flush with its top and bottom.
fn split_slot() -> Coupon {
    let job = Job {
        machine: "xyzac-table-table".into(),
        workholding: Some(Workholding::None),
        stock: Stock::grown([0.3, 0.3, 0.0], [0.3, 0.3, 0.0]),
        ..Default::default()
    };
    Coupon::open_with(SPLIT_SLOT, job)
}

/// An em10 flat finish of the one planar face facing `normal` at `level`
/// along it, its tool direction picked from that face.
fn flat_finish(part: &Part, id: &str, normal: Vec3, level: f64) -> Operation {
    let along =
        |v: &Value| serde_json::from_value(v.clone()).map(|v| Vec3::from_array(v).dot(normal));
    let faces = part.analysis["faces"].as_array().unwrap();
    let found: Vec<u64> = faces
        .iter()
        .filter(|f| {
            f["kind"] == "plane"
                && along(&f["direction"]).is_ok_and(|d| d > 1.0 - 1e-9)
                && along(&f["centroid"]).is_ok_and(|d| (d - level).abs() < 1e-4)
        })
        .filter_map(|f| f["id"].as_u64())
        .collect();
    let [face] = found[..] else {
        panic!("faces facing {normal:?} at {level}: {found:?}")
    };
    let axis = json!({"kind": "tool_axis", "axis": normal.to_array(), "from": {"face": face}});
    let mut op = Operation {
        id: id.into(),
        setup: "top".into(),
        targets: Some(OperationTargets {
            faces: vec![face],
            ..Default::default()
        }),
        orientation: Some(serde_json::from_value(axis).unwrap()),
        ..Operation::new(OpKind::FlatFinish)
    };
    op.overrides.insert("tool".into(), json!("em10"));
    op
}

/// Each outside long side, picked alone, is finished along its own normal.
/// Known answers: every fed move runs along the normal and every cut lies in
/// the face's plane, 12 along it.
#[test]
fn a_flat_finish_cuts_the_outside_face_its_direction_was_picked_from() {
    let coupon = split_slot();
    let cases = [
        ("5b0e7d2a-91c4-4f3e-8a6d-2c7f19e04b81", Vec3::Y),
        ("e8a43f17-6d25-4b9a-b0c2-7f1e5d3a9c64", Vec3::NEG_Y),
    ];
    let ops = cases.map(|(id, normal)| flat_finish(&coupon.part, id, normal, 12.0));
    let planned = coupon.plan(ops.to_vec());
    for (id, normal) in cases {
        let result = outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
        let path = (planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths))
        .find(|path| path.op.0 == id)
        .unwrap_or_else(|| panic!("{id} has no toolpath: {result}"));
        let mut cuts = 0;
        for span in &path.spans {
            let moves = match span {
                Span::ConstantAxis { axis, moves } => {
                    let along = axis.get().dot(normal);
                    assert!(along > 1.0 - 1e-9, "{id} runs along {:?}", axis.get());
                    moves
                }
                Span::Reposition { .. } | Span::Event(_) => continue,
                other => panic!("{id}: unexpected flat finish motion {other:?}"),
            };
            for motion in moves.iter().filter(|motion| motion.kind == MoveKind::Cut) {
                for tip in [motion.curve.start(), motion.curve.end()] {
                    let off = tip.dot(normal) - 12.0;
                    assert!(
                        off.abs() < 0.02,
                        "{id} cuts {off:.3} mm off its face at {tip:?}"
                    );
                }
                cuts += 1;
            }
        }
        assert!(cuts > 0, "{id} has no cut: {result}");
    }
}

/// Each slot wall faces the other half across the 10 mm slot, so along its
/// normal the tool would come through that half. A flat finish picked there
/// is refused for want of room, as on bearing-block's faces 4 and 6, and
/// planning turns no other operation to an angle.
#[test]
fn a_flat_finish_refuses_a_slot_wall_facing_the_other_half() {
    let coupon = split_slot();
    let cases = [
        ("1f6c9b34-2a87-4d50-9e1b-a3d48c7f2e06", Vec3::Y),
        ("a72d05e9-c3b1-4e68-8f24-6b9e1a0d5c37", Vec3::NEG_Y),
    ];
    let ops = cases.map(|(id, normal)| flat_finish(&coupon.part, id, normal, -5.0));
    let planned = coupon.plan(ops.to_vec());
    for op in &ops {
        let result = outcome(&planned, &op.id);
        assert_eq!(result["status"], "refused", "{result}");
        let reason = result["reason"].as_str().unwrap_or_default();
        assert!(reason.contains("no room for the cutter"), "{result}");
    }
    for op in &planned.job.operations {
        let asked = ops.iter().find(|asked| asked.id == op.id);
        let expected = asked.and_then(|asked| asked.orientation);
        assert_eq!(op.orientation, expected, "{} turned", op.id);
    }
}
