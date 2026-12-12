//! A job planned on a stock model written outside the core: the voxel stock
//! of `chipwise-gate-extension`'s tests, supplied through a
//! [chipwise_stockview::StockBuilder]. The application names no stock model
//! of its own on this path.

use std::sync::{Arc, Mutex};

use chipwise_cam::{OperationPlanningSource, Planned, Planner};
use chipwise_geom::Point3;
use chipwise_stockview::{Built, DexelStock, StockBlank, StockBuilder, StockView};

#[path = "support/coupon.rs"]
mod coupon;
#[path = "../../chipwise-gate-extension/tests/voxel/model.rs"]
#[allow(dead_code)]
mod voxel;
#[path = "support/wavefront.rs"]
mod wavefront;

use voxel::VoxelStock;

const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");
const PITCH: f64 = 0.5;

/// Builds a voxel stock for a box blank, and remembers what it was asked for.
#[derive(Default)]
struct Voxels(Mutex<Vec<StockBlank>>);

impl StockBuilder for Voxels {
    fn identity(&self) -> [u8; 32] {
        let mut identity = [0; 32];
        identity[..6].copy_from_slice(b"voxels");
        identity[8..16].copy_from_slice(&PITCH.to_le_bytes());
        identity
    }

    fn build(
        &self,
        blank: StockBlank,
        _tolerance: f64,
    ) -> Result<Built, chipwise_finding::Finding> {
        self.0.lock().unwrap().push(blank);
        let StockBlank::Box(bounds) = blank else {
            return Err(chipwise_stockview::stock_refusal(
                "unsupported_blank",
                "The voxel stock models a box blank only.",
            ));
        };
        Ok(Built {
            stock: Arc::new(VoxelStock::new(bounds, PITCH)),
            coarse: None,
        })
    }
}

fn source(planned: &Planned, id: &str) -> OperationPlanningSource {
    let outcome = planned
        .operation_outcomes
        .iter()
        .find(|outcome| outcome["id"] == id)
        .unwrap();
    outcome
        .planning
        .expect("how the operation was planned")
        .source
}

#[test]
fn a_job_plans_on_a_stock_model_written_outside_the_core() {
    let coupon = coupon::Coupon::open(FLIP);
    // Facing reads the blank. The profile after it reads the stock facing left.
    let facing = coupon.suggestion("top", "facing");
    let profile = coupon.suggestion("top", "outside_profile");
    let job = coupon.job(vec![
        coupon::suggested(&facing),
        coupon::suggested(&profile),
    ]);
    let builder = Arc::new(Voxels::default());
    let mut planner = Planner::default().with_stock_builder(builder.clone());
    let planned = planner
        .plan_with_final_stock_with_registry(&coupon.part, job.clone(), wavefront::registry())
        .unwrap();
    for id in [&facing, &profile] {
        let result = coupon::outcome(&planned, id);
        assert_eq!(result["status"], "planned", "{result}");
        assert_eq!(source(&planned, id), OperationPlanningSource::Planned);
    }
    assert_eq!(
        coupon::program(&planned, "top"),
        [facing.as_str(), profile.as_str()]
    );

    // The job's stock is the builder's model, built once from the job's blank.
    let built = builder.0.lock().unwrap().clone();
    let [StockBlank::Box(blank)] = built[..] else {
        panic!("one box blank: {built:?}");
    };
    let stock = planned.committed_stock().expect("the final stock");
    assert!(DexelStock::behind(stock.as_ref()).is_none());
    let voxels = stock
        .as_any()
        .downcast_ref::<VoxelStock>()
        .expect("the stock the job ends with is a voxel stock");

    // Facing took the layer above the part and left the part's own top.
    let uncut = VoxelStock::new(blank, PITCH);
    assert!(voxels.cells_left() < uncut.cells_left());
    let centre = blank.center();
    let part_top = coupon.part.bbox.max[2];
    assert!(blank.max.z - part_top > PITCH, "{blank:?} {part_top}");
    let above = Point3::new(centre.x, centre.y, part_top + PITCH);
    let below = Point3::new(centre.x, centre.y, part_top - PITCH);
    assert!(uncut.occupied(above).unwrap().inside);
    assert!(!stock.occupied(above).unwrap().inside);
    assert!(stock.occupied(below).unwrap().inside);

    // The same job again. Facing read the blank, which the builder's
    // identity names: it is reused. The model promises no fingerprint for
    // the stock facing left, so the profile that read it is planned again,
    // to the same toolpath. That stock is the first plan's, found by the
    // toolpath that cut it, and the blank is not built again.
    let again = planner
        .plan_with_final_stock_with_registry(&coupon.part, job, wavefront::registry())
        .unwrap();
    assert_eq!(source(&again, &facing), OperationPlanningSource::Reused);
    assert_eq!(source(&again, &profile), OperationPlanningSource::Planned);
    assert_eq!(
        serde_json::to_value(&again.programs[0].toolpaths[..]).unwrap(),
        serde_json::to_value(&planned.programs[0].toolpaths[..]).unwrap()
    );
    assert_eq!(builder.0.lock().unwrap().len(), 1);
}
