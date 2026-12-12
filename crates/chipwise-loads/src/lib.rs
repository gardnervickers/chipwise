//! Opt-in nominal toolpath analysis. No mutation, posting or scheduling.
#![forbid(unsafe_code)]
pub mod plot;
mod rates;
mod replay;
pub use rates::{Calculator, Policy, Reading};
pub use replay::ReplayConfig;

use chipwise_feeds::{
    ProfileSnapshot,
    physics::{Band, Contact, Motion},
};
use chipwise_stockview::{BandResolution, Engagement, EngagementHeading};
use chipwise_toolpath::ToolpathDocument;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Report {
    pub tool: String,
    pub machine: String,
    pub material: String,
    pub spindle_range: Option<String>,
    pub policy: Policy,
    #[serde(flatten)]
    pub stock: ReplayConfig,
    pub samples: Vec<Sample>,
    pub stock_removed_mm3: f64,
    pub predicted_removed_mm3: Option<f64>,
    pub actual_spacing_mm: [f64; 3],
}

#[derive(Debug, Serialize)]
pub struct Sample {
    pub op: String,
    pub span: usize,
    pub item: usize,
    pub lowered_move: usize,
    pub time_s: f64,
    pub distance_mm: Option<f64>,
    pub tip_mm: [f64; 3],
    pub rpm: Option<f64>,
    pub feed_mm_min: Option<f64>,
    pub reading: Reading,
}

/// Consume only engagement from the stock immediately before this sample.
/// StockView's positive direction is axis × forward. A clockwise spindle
/// turns the other way, hence negate and exchange both endpoints.
fn measure(
    calc: &Calculator,
    radius: f64,
    engagement: &Engagement,
    rpm: Option<f64>,
    feed: Option<f64>,
    unsupported: Option<&str>,
) -> Result<Reading, String> {
    let (Some(rpm), Some(center_mm_min)) = (rpm, feed) else {
        return Ok(Reading {
            coverage: "unsupported",
            status: "unmodeled",
            reason: Some(unsupported.unwrap_or("missing commanded rate").into()),
            advance_per_tooth_mm: None,
            loads: None,
            controlling: None,
            margins: vec![],
            suggested_feed_mm_min: None,
            suggested_limit: None,
        });
    };
    let motion = Motion { rpm, center_mm_min };
    let read = |contact, reason: Option<&str>| {
        let mut reading = calc.evaluate(motion, contact).map_err(|e| e.message)?;
        if let Some(reason) = reason {
            reading.reason = Some(reason.into());
        }
        Ok(reading)
    };
    if let Some(reason) = unsupported {
        return read(Contact::Unsupported, Some(reason));
    }
    if !matches!(engagement.heading,EngagementHeading::Lateral{axial_fraction,..} if axial_fraction.abs()<=1e-12)
    {
        return read(Contact::Unsupported, Some("motion has an axial component"));
    }
    let mut rings = Vec::new();
    for b in engagement.bands.iter().filter(|b| !b.angles.is_empty()) {
        if b.resolution == BandResolution::Unresolved {
            return read(
                Contact::Unresolved,
                Some("engaged ring below stock resolution"),
            );
        }
        if b.axial_mm[0] >= b.axial_mm[1] || (b.radius_mm - radius).abs() > 1e-9 * radius {
            return read(Contact::Unsupported, Some("non-cylindrical contact"));
        }
        let arcs: Vec<_> = b
            .angles
            .iter()
            .rev()
            .map(|a| [-a.end_rad, -a.start_rad])
            .collect();
        rings.push((b.axial_mm, arcs));
    }
    if rings.is_empty() {
        return if engagement.axial_extent_mm.is_none() && !engagement.bands.is_empty() {
            read(Contact::Air, None)
        } else {
            read(Contact::Unresolved, Some("missing ring evidence"))
        };
    }
    let bands: Vec<_> = rings
        .iter()
        .map(|(z, arcs)| Band {
            z_from_tip_mm: *z,
            arcs,
        })
        .collect();
    read(Contact::Lateral(&bands), None)
}

/// The same terminal stock snapshot that produced the chronological samples.
pub struct Analysis {
    pub report: Report,
    pub stock: std::sync::Arc<dyn chipwise_stockview::StockSnapshot>,
}

pub fn analyze(
    profiles: &ProfileSnapshot,
    range: Option<&str>,
    policy: Policy,
    doc: &ToolpathDocument,
    stock: ReplayConfig,
) -> Result<Analysis, String> {
    let calc = Calculator::new(profiles, range, policy).map_err(|e| e.message)?;
    let (final_stock, samples, stock_removed_mm3) = replay::replay(profiles, doc, &stock, &calc)?;
    // A travel move can also remove material. Only compare totals on paths
    // where every motion was sampled and modeled as cutting or known air.
    let covered = doc
        .toolpaths
        .iter()
        .flat_map(|p| &p.spans)
        .all(|span| match span {
            chipwise_toolpath::Span::Event(_) => true,
            chipwise_toolpath::Span::ConstantAxis { moves, .. } => {
                moves.iter().all(|m| m.kind.is_cutting())
            }
            _ => false,
        });
    let predicted_removed_mm3 = if covered && !samples.is_empty() {
        samples
            .iter()
            .map(|s| Some(s.distance_mm? * s.reading.loads?.area_mm2))
            .sum::<Option<f64>>()
    } else {
        None
    };
    let report = Report {
        stock_removed_mm3,
        predicted_removed_mm3,
        actual_spacing_mm: final_stock.spacing(),
        tool: profiles.tool.name.clone(),
        machine: profiles.machine.name.clone(),
        material: profiles.material.name.clone(),
        spindle_range: range.map(String::from).or_else(|| {
            profiles
                .machine
                .speed_ranges
                .first()
                .map(|r| r.name.clone())
        }),
        policy: calc.policy(),
        stock,
        samples,
    };
    Ok(Analysis {
        report,
        stock: std::sync::Arc::new(final_stock),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::Unit3;
    use chipwise_stockview::{AngleInterval, EngagementBand};

    #[test]
    fn clockwise_reflects_signed_angles_and_no_unresolved_ring_is_dropped() {
        let p: ProfileSnapshot =
            serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
        let calc = Calculator::new(&p, None, Policy::default()).unwrap();
        let radius = p.tool.diameter_mm / 2.0;
        let ring = |axial_mm: [f64; 2], start_rad, end_rad| EngagementBand {
            axial_mm,
            sample_z_mm: (axial_mm[0] + axial_mm[1]) / 2.0,
            radius_mm: radius,
            resolution: BandResolution::Resolved,
            angles: vec![AngleInterval { start_rad, end_rad }],
        };
        let mut engagement = Engagement {
            heading: EngagementHeading::Lateral {
                forward: Unit3::X,
                axial_fraction: 0.0,
            },
            bands: vec![ring([0.0, 2.0], -0.4, 0.2), ring([5.0, 6.0], 0.5, 1.42)],
            axial_extent_mm: Some([0.0, 6.0]),
            max_angle_rad: 0.92,
            ap_mm: 6.0,
            ae_mm: None,
            summary_uses_unresolved: false,
        };
        let load = |eng: &Engagement| {
            measure(&calc, radius, eng, Some(3000.0), Some(300.0), None).unwrap()
        };
        let expected = calc
            .evaluate(
                Motion {
                    rpm: 3000.0,
                    center_mm_min: 300.0,
                },
                Contact::Lateral(&[
                    Band {
                        z_from_tip_mm: [0.0, 2.0],
                        arcs: &[[-0.2, 0.4]],
                    },
                    Band {
                        z_from_tip_mm: [5.0, 6.0],
                        arcs: &[[-1.42, -0.5]],
                    },
                ]),
            )
            .unwrap();
        assert_eq!(
            load(&engagement).loads.unwrap().peak_resultant_force_n,
            expected.loads.unwrap().peak_resultant_force_n
        );
        engagement.bands[0].resolution = BandResolution::Unresolved;
        let mixed = load(&engagement);
        assert_eq!(mixed.coverage, "unresolved");
        assert!(mixed.loads.is_none() && mixed.suggested_feed_mm_min.is_none());
    }
}
