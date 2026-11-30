//! Run with `cargo run -p chipwise-engagement --example side_pass_feeds`.
use chipwise_engagement::{Bounds, EngagementModel, Move, Settings, Shape, Tool};
use chipwise_feeds::{Range, RecommendationRequest, recommend_cut};
use serde_json::Value;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fixtures: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/rust-feeds/evaluate_cut.json"
    ))?;
    let baseline = fixtures["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "flat-baseline")
        .expect("frozen reference machine, tool and material");
    let mut request: RecommendationRequest =
        serde_json::from_value(baseline["input"]["request"].clone())?;
    let cutter = Tool {
        shape: Shape::Flat,
        radius: request.profiles.tool.diameter_mm / 2.0,
        flute_length: request
            .profiles
            .tool
            .flute_length_mm
            .ok_or("missing flute length")?,
    };

    // The second pass shifts the cutter by half a radius along a straight slot wall.
    let stock = Bounds {
        min: [0.0, -10.0, -8.0],
        max: [40.0, 10.0, 0.0],
    };
    let pass = |y| Move {
        from: [-10.0, y, -2.0],
        to: [50.0, y, -2.0],
        tool: Some(cutter),
        dir: 1,
        rapid: false,
    };
    let model = EngagementModel::new(
        vec![stock],
        vec![pass(0.0), pass(cutter.radius / 2.0)],
        Settings::default(),
    )?;
    let contact = model.sample(1, 0.5)?;

    // At this point fresh stock has a rectangular transverse section of width ae
    // and height ap. Corners, ramps and shaped tools require a different mapping.
    let depth = contact
        .axial_depth_mm
        .filter(|&d| d > 0.0)
        .ok_or("no side contact")?;
    let width = contact.swept_area_mm2.ok_or("unknown swept area")? / depth;
    request.constraints.doc_mm = Range::fixed(depth);
    request.constraints.woc_mm = Range::fixed(width);
    request.constraints.radial_chip_thinning = Some(true);
    let cut = recommend_cut(&request)?;
    let rate = contact
        .removal_rate_mm3_min(cut.feed_mm_min)
        .ok_or("unknown removal rate")?;
    println!(
        "Measured ae {width:.3} mm, ap {depth:.3} mm, contact {:.1}°.\n\
         At {:.0} rpm and {:.1} mm/min the predicted removal is {rate:.1} mm³/min.",
        contact.angle_deg.ok_or("unknown contact angle")?,
        cut.rpm,
        cut.feed_mm_min,
    );

    // Independent expected width from the programmed lateral displacement.
    assert!((width - cutter.radius / 2.0).abs() < 0.04);
    assert!((depth - 2.0).abs() < 0.001);
    assert!((rate - 1000.0 * cut.mrr_cm3_min).abs() < 1e-6);
    Ok(())
}

#[test]
fn steady_side_pass_feeds_the_native_calculator() {
    main().unwrap();
}
