//! Geometric warnings independent of cutting loads. The workpiece shape
//! here is the stock entering this setup, before any of its cuts.

use super::{CONTACT_TOLERANCE_MM, bounds, caution, threshold};
use crate::{Bounds, engine::environment};
use chipwise_finding::{Finding, code};
use chipwise_geom::{Point3, PointIn};
use chipwise_stockview::StockSnapshot;
use serde_json::Value;

const MAX_PROUD_TO_GRIP: f64 = 4.;
const SAMPLES_ALONG_JAW: usize = 32;
const SAMPLES_UP_JAW: usize = 8;

pub(crate) fn grip_findings(
    setup: &Value,
    entry: Option<&dyn StockSnapshot>,
) -> Option<Vec<Finding>> {
    let vise = &setup["vise"];
    let grip = vise["gripDepth"].as_f64().filter(|g| *g > 0.)?;
    let stock = bounds(&setup["gripped_stock"])?;
    let along = usize::from(vise["axis"] == "Y");
    let across = 1 - along;
    let length = (stock.max[along] - stock.min[along]).min(vise["jawWidth"].as_f64()?);
    let width = stock.max[across] - stock.min[across];
    let jaw_top = stock.min[2] + grip;
    let proud = stock.max[2] - jaw_top;
    let mut reasons = Vec::new();
    if proud > MAX_PROUD_TO_GRIP * grip {
        reasons.push(threshold(
            code::GRIP_HEIGHT,
            proud,
            MAX_PROUD_TO_GRIP * grip,
            format!("The stock stands {proud:.2} mm above the jaws for a {grip:.2} mm grip."),
        ));
    }

    if width.min(length) <= grip / 2. {
        reasons.push(threshold(
            code::GRIP_WIDTH,
            width.min(length),
            grip / 2.,
            format!(
                "The grip spans only {:.2} mm on its narrow side.",
                width.min(length)
            ),
        ));
    } else if let Some(stock_view) = entry {
        match jaw_coverage(setup, stock_view, stock, along, length, grip) {
            Some(fraction) if fraction < 0.75 => reasons.push(Finding {
                resolution: Some(
                    stock_view.sampling_pitch().unwrap_or(0.)
                        .max(length / SAMPLES_ALONG_JAW as f64)
                        .max(grip / SAMPLES_UP_JAW as f64),
                ),
                ..threshold(
                    code::JAW_COVERAGE,
                    100. * fraction,
                    75.,
                    format!(
                        "Only {:.0}% of the weaker jaw’s sampled grip has material behind it. Check for thin or rounded features.",
                        100. * fraction
                    ),
                )
            }),
            None => reasons.push(caution(
                code::JAW_COVERAGE_UNKNOWN, "Could not check the shape between the jaws.",
            )),
            _ => {}
        }
    }
    // Bounds can screen for overlap, but cannot establish that a particular
    // face is finished. Report the envelope and the remaining side allowance.
    if let Some(part) = bounds(&setup["part_bounds"]) {
        let overlap = jaw_top - part.min[2];
        let skin = (part.min[across] - stock.min[across]).min(stock.max[across] - part.max[across]);
        if overlap > CONTACT_TOLERANCE_MM && skin <= CONTACT_TOLERANCE_MM {
            reasons.push(threshold(
                code::JAW_WALL_CONTACT,
                skin,
                CONTACT_TOLERANCE_MM,
                "The jaws reach the finished part envelope. Check for contact on finished walls.",
            ));
        } else if overlap > 4. * skin && skin > CONTACT_TOLERANCE_MM {
            reasons.push(threshold(
                code::JAW_SIDE_CLEARANCE,
                overlap,
                4. * skin,
                format!("The jaws reach {overlap:.2} mm up the part with only {skin:.2} mm of side allowance. Check clearance to the finished wall."),
            ));
        }
    }
    (!reasons.is_empty()).then_some(reasons)
}

/// Sample the near face and its backing on each jaw. The second point
/// distinguishes thin fingers from a full-width landing. Do not credit
/// positive samples as measured contact area in the load model.
fn jaw_coverage(
    setup: &Value,
    view: &dyn StockSnapshot,
    stock: Bounds,
    along: usize,
    length: f64,
    grip: f64,
) -> Option<f64> {
    let (frame, _) = environment::operation_frame(setup).ok()?;
    let across = 1 - along;
    let center = stock.min[along].midpoint(stock.max[along]);
    let width = stock.max[across] - stock.min[across];
    let inset = view.sampling_error().max(CONTACT_TOLERANCE_MM);
    let backing = (grip * 0.6).min(width / 2.);
    if inset >= backing {
        return None;
    }
    let mut least = 1.0_f64;
    for (face, sign) in [(stock.min[across], 1.), (stock.max[across], -1.)] {
        let mut points = Vec::with_capacity(SAMPLES_ALONG_JAW * SAMPLES_UP_JAW * 2);
        for i in 0..SAMPLES_ALONG_JAW {
            for j in 0..SAMPLES_UP_JAW {
                let mut p = Point3::ZERO;
                p[along] = center + length * ((i as f64 + 0.5) / SAMPLES_ALONG_JAW as f64 - 0.5);
                p.z = stock.min[2] + grip * (j as f64 + 0.5) / SAMPLES_UP_JAW as f64;
                for offset in [inset, backing] {
                    p[across] = face + sign * offset;
                    points.push(frame.apply_point(PointIn::new(p)).into_inner());
                }
            }
        }
        let occupied = view.occupied_batch(&points);
        let mut supported = 0;
        for pair in occupied.chunks_exact(2) {
            let near = pair[0].as_ref().ok()?.inside;
            let behind = pair[1].as_ref().ok()?.inside;
            supported += usize::from(near && behind);
        }
        least = least.min(supported as f64 / (SAMPLES_ALONG_JAW * SAMPLES_UP_JAW) as f64);
    }
    Some(least)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::Aabb3;
    use chipwise_stockview::{AnalyticStock, StockBlank};
    use serde_json::json;

    fn vise() -> Value {
        json!({
            "vise":{"gripDepth":6., "axis":"X", "jawWidth":20.},
            "gripped_stock":{"min":[-10.,-10.,0.],"max":[10.,10.,20.]},
            "part_bounds":{"min":[-8.,-8.,1.],"max":[8.,8.,19.]},
            "rotation":[[0.,1.,0.],[-1.,0.,0.],[0.,0.,1.]], "origin_model":[50.,0.,0.]
        })
    }

    #[test]
    fn grip_finding_reads_the_entry_shape_in_the_setup_frame() {
        let block = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(40., -10., 0.),
                max: Point3::new(60., 10., 20.),
            }),
            0.01,
        )
        .unwrap();
        let round = AnalyticStock::new(
            StockBlank::Cylinder {
                start: Point3::new(50., 0., 0.),
                end: Point3::new(50., 0., 20.),
                radius: 10.,
            },
            0.01,
        )
        .unwrap();
        let mut setup = vise();
        for axis in ["X", "Y"] {
            setup["vise"]["axis"] = json!(axis);
            assert!(grip_findings(&setup, Some(&block)).is_none());
            let findings = grip_findings(&setup, Some(&round)).unwrap();
            let coverage = &findings[0];
            assert_eq!(coverage.code, code::JAW_COVERAGE);
            assert_eq!(coverage.limit, Some(75.));
            assert!(coverage.observed.unwrap() < 75.);
            assert_eq!(coverage.resolution, Some(0.75));
        }
    }

    #[test]
    fn grip_finding_flags_height_thin_tips_and_finished_faces() {
        let mut setup = vise();
        setup["gripped_stock"]["max"][2] = json!(30.);
        assert!(grip_findings(&setup, None).is_none());
        setup["gripped_stock"]["max"][2] = json!(42.5);
        let findings = grip_findings(&setup, None).unwrap();
        assert_eq!(findings[0].code, code::GRIP_HEIGHT);
        assert_eq!(findings[0].observed, Some(36.5));
        assert_eq!(findings[0].limit, Some(24.));
        assert!(findings[0].text().contains("36.50 mm"));
        let mut setup = vise();
        setup["part_bounds"]["min"][1] = json!(-9.);
        assert!(
            grip_findings(&setup, None).unwrap()[0]
                .text()
                .contains("1.00 mm of side allowance")
        );
        setup["part_bounds"]["min"][1] = json!(-10.);
        assert!(
            grip_findings(&setup, None).unwrap()[0]
                .text()
                .contains("finished walls")
        );
        setup["gripped_stock"]["max"][0] = json!(-7.);
        let findings = grip_findings(&setup, None).unwrap();
        assert_eq!(findings[0].code, code::GRIP_WIDTH);
        assert_eq!(findings[0].observed, Some(3.));
        assert_eq!(findings[0].limit, Some(3.));
        setup["vise"] = Value::Null;
        assert!(grip_findings(&setup, None).is_none());
    }
}
