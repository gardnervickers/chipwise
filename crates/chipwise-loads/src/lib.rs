//! Opt-in nominal toolpath analysis. No mutation, posting or scheduling.
#![forbid(unsafe_code)]
pub mod plot;
mod query;
mod rates;
mod replay;
mod statistics;
pub use query::{Metric, Peak};
pub use rates::{Calculator, Policy, Reading};
pub use replay::{ReplayConfig, ReplayOptions, analyze, analyze_with_tools};
pub use statistics::{Statistics, Summary};

use chipwise_feeds::physics::{Band, Contact, MillingEdge, Motion, SurfaceBand};
use chipwise_stockview::{BandResolution, Engagement, EngagementDensity, EngagementHeading};
use chipwise_toolpath::SpindleDirection;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Report {
    pub tool: String,
    pub machine: String,
    pub material: String,
    pub spindle_range: Option<String>,
    pub policy: Policy,
    #[serde(flatten)]
    pub density: EngagementDensity,
    pub adaptive_step_mm: Option<f64>,
    /// Initial RPM, before any events in the first path.
    pub rpm: Option<f64>,
    /// Requested box blank, absent for an existing stock snapshot.
    pub min_mm: Option<[f64; 3]>,
    pub max_mm: Option<[f64; 3]>,
    pub pitch_mm: Option<f64>,
    pub samples: Vec<Sample>,
    pub stock_removed_mm3: Option<f64>,
    pub predicted_removed_mm3: Option<f64>,
    pub actual_spacing_mm: Option<[f64; 3]>,
}

#[derive(Debug, Serialize)]
pub struct Sample {
    pub op: String,
    /// Zero-based path in this analysis, even when operations share names.
    pub path_index: usize,
    /// Half-open intervals represented by this probe, including its left endpoint.
    pub interval_time_s: [f64; 2],
    pub interval_distance_mm: [f64; 2],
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

/// Display only. A partial estimate includes every observed strip at its
/// sampled extent. It has no limit assessment or feed recommendation.
#[derive(Debug)]
pub struct Preview {
    pub loads: Option<chipwise_feeds::physics::Loads>,
    pub spindle_utilization: Option<f64>,
    pub reason: Option<String>,
    pub partial: bool,
}

impl From<Reading> for Preview {
    fn from(reading: Reading) -> Self {
        Self {
            spindle_utilization: reading.spindle_utilization(),
            loads: reading.loads,
            reason: reading.reason,
            partial: false,
        }
    }
}

enum Mode {
    Strict,
    Suggest,
    Preview,
}

impl Calculator {
    /// Estimate all observed contact for display, including a sample where
    /// every engaged strip is unresolved. Missing evidence remains a gap.
    pub fn preview_engagement(
        &self,
        engagement: &Engagement,
        motion: Motion,
    ) -> Result<Preview, String> {
        let reading = measure(
            self,
            engagement,
            Some(motion.rpm),
            Some(motion.center_mm_min),
            None,
            Mode::Preview,
        )?;
        let mut preview = Preview::from(reading);
        preview.partial = preview.loads.is_some()
            && engagement
                .bands
                .iter()
                .any(|b| !b.angles.is_empty() && b.resolution == BandResolution::Unresolved);
        Ok(preview)
    }

    /// Read one clockwise fixed-axis sample without searching for a feed.
    /// The caller supplies the pre-cut engagement and actual tool-center rate.
    pub fn evaluate_engagement(
        &self,
        engagement: &Engagement,
        motion: Motion,
    ) -> Result<Reading, String> {
        measure(
            self,
            engagement,
            Some(motion.rpm),
            Some(motion.center_mm_min),
            None,
            Mode::Strict,
        )
    }
}

/// Consume only engagement from the stock immediately before this sample.
/// StockView's positive direction is axis × forward. A clockwise spindle
/// turns the other way, hence negate and exchange both endpoints.
fn measure(
    calc: &Calculator,
    engagement: &Engagement,
    rpm: Option<f64>,
    feed: Option<f64>,
    unsupported: Option<&str>,
    mode: Mode,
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
        let mut reading = calc
            .read(motion, contact, matches!(mode, Mode::Suggest))
            .map_err(|e| e.message)?;
        if let Some(reason) = reason {
            reading.reason = Some(reason.into());
        }
        Ok(reading)
    };
    if let Some(reason) = unsupported {
        return read(Contact::Unsupported, Some(reason));
    }
    let axial_fraction = match engagement.heading {
        EngagementHeading::Lateral { axial_fraction, .. } => axial_fraction,
        EngagementHeading::Axial { toward_spindle, .. } => {
            if toward_spindle {
                1.0
            } else {
                -1.0
            }
        }
        EngagementHeading::Swing { .. } => {
            return read(Contact::Unsupported, Some("rotating tool axis"));
        }
    };
    let exact_lateral = axial_fraction.abs() <= 1e-12
        && matches!(
            calc.model.edge(),
            MillingEdge::Cylinder | MillingEdge::Round { .. } | MillingEdge::Cone { .. }
        );
    let rings = engagement.bands.iter().filter(|b| !b.angles.is_empty());
    let mut arcs = Vec::with_capacity(rings.clone().map(|b| b.angles.len()).sum());
    for b in rings.clone() {
        if !matches!(mode, Mode::Preview) && b.resolution == BandResolution::Unresolved {
            return read(
                Contact::Unresolved,
                Some("Stock grid cannot resolve the cutting depth"),
            );
        }
        // Height and radial checks make a mismatched shape visible, including
        // a tool with the correct envelope and a different nose.
        let [lo, hi] = b.axial_mm;
        let z = lo.midpoint(hi);
        if lo > hi
            || (lo == hi) != b.slope.is_none()
            || !b.sample_z_mm.is_finite()
            || (b.sample_z_mm - z).abs() > 1e-9 * z.abs()
        {
            return read(
                Contact::Unsupported,
                Some("invalid surface band midpoint or slope"),
            );
        }
        if exact_lateral && b.slope.is_none() {
            return read(
                Contact::Unsupported,
                Some("face contact during pure lateral motion"),
            );
        }
        if b.slope.is_some() && calc.model.edge() != MillingEdge::Profile {
            let Ok(radius) = calc.model.edge_radius_mm(z) else {
                return read(
                    Contact::Unsupported,
                    Some("ring outside the modeled cutting edge"),
                );
            };
            if !b.radius_mm.is_finite() || (b.radius_mm - radius).abs() > 1e-9 * radius {
                return read(
                    Contact::Unsupported,
                    Some("ring radius differs from the modeled cutting edge"),
                );
            }
        }
        arcs.extend(b.angles.iter().rev().map(|a| [-a.end_rad, -a.start_rad]));
    }
    if arcs.is_empty() {
        return if engagement.axial_extent_mm.is_none() && !engagement.bands.is_empty() {
            read(Contact::Air, None)
        } else {
            read(Contact::Unresolved, Some("missing ring evidence"))
        };
    }
    if calc.drill
        && !matches!(
            engagement.heading,
            EngagementHeading::Axial {
                toward_spindle: false,
                ..
            }
        )
    {
        return read(
            Contact::Unsupported,
            Some("drill cutting requires axial motion into stock"),
        );
    }
    let mut offset = 0;
    let contact = rings.map(|b| {
        let start = offset;
        offset += b.angles.len();
        (b, &arcs[start..offset])
    });
    if exact_lateral {
        let bands: Vec<_> = contact
            .map(|(b, arcs)| Band {
                z_from_tip_mm: b.axial_mm,
                arcs,
            })
            .collect();
        read(Contact::Lateral(&bands), None)
    } else {
        let bands: Vec<_> = contact
            .map(|(b, arcs)| SurfaceBand {
                axial_mm: b.axial_mm,
                radial_mm: b.radial_mm,
                radius_mm: b.radius_mm,
                slope: b.slope,
                arcs,
            })
            .collect();
        read(
            Contact::Surface {
                axial_fraction,
                bands: &bands,
            },
            None,
        )
    }
}

/// The same terminal stock snapshot that produced the chronological samples.
pub struct Analysis {
    pub report: Report,
    /// Final direction, including trailing spindle events. The snapshot holds RPM.
    pub spindle_direction: SpindleDirection,
    pub stock: std::sync::Arc<dyn chipwise_stockview::StockSnapshot>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_feeds::ProfileSnapshot;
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
            radial_mm: [radius; 2],
            slope: Some(0.0),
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
            calc.evaluate_engagement(
                eng,
                Motion {
                    rpm: 3000.0,
                    center_mm_min: 300.0,
                },
            )
            .unwrap()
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
        engagement.bands[0].sample_z_mm = 0.75;
        assert_eq!(load(&engagement).coverage, "unsupported");
        engagement.bands[0].sample_z_mm = 1.0;
        engagement.bands[0].radius_mm = radius / 2.0;
        let wrong_edge = load(&engagement);
        assert_eq!(wrong_edge.coverage, "unsupported");
        assert!(wrong_edge.loads.is_none());
        engagement.bands[0].radius_mm = radius;
        engagement.bands[0].resolution = BandResolution::Unresolved;
        let mixed = load(&engagement);
        assert_eq!(mixed.coverage, "unresolved");
        assert!(mixed.loads.is_none() && mixed.suggested_feed_mm_min.is_none());
        let motion = Motion {
            rpm: 3000.,
            center_mm_min: 300.,
        };
        let preview = calc.preview_engagement(&engagement, motion).unwrap();
        assert!(preview.partial && preview.spindle_utilization.unwrap() > 0.);
        assert_eq!(
            preview.loads.unwrap().area_mm2,
            expected.loads.unwrap().area_mm2
        );
        engagement.bands[1].resolution = BandResolution::Unresolved;
        engagement.summary_uses_unresolved = true;
        let uncertain = calc.preview_engagement(&engagement, motion).unwrap();
        assert!(uncertain.partial);
        assert_eq!(uncertain.spindle_utilization, preview.spindle_utilization);
        assert_eq!(
            uncertain.loads.unwrap().area_mm2,
            expected.loads.unwrap().area_mm2
        );
        for mode in [Mode::Strict, Mode::Suggest] {
            let strict = measure(
                &calc,
                &engagement,
                Some(motion.rpm),
                Some(motion.center_mm_min),
                None,
                mode,
            )
            .unwrap();
            assert_eq!(strict.coverage, "unresolved");
            assert!(strict.loads.is_none() && strict.suggested_feed_mm_min.is_none());
        }
    }

    #[test]
    fn partial_preview_requires_real_contact_and_supported_motion() {
        let p: ProfileSnapshot =
            serde_json::from_str(include_str!("../examples/profile.json")).unwrap();
        let calc = Calculator::new(&p, None, Policy::default()).unwrap();
        let motion = Motion {
            rpm: 3000.,
            center_mm_min: 300.,
        };
        let preview =
            |engagement: &Engagement| calc.preview_engagement(engagement, motion).unwrap();
        let radius = p.tool.diameter_mm / 2.;
        let mut engagement = Engagement {
            heading: EngagementHeading::Lateral {
                forward: Unit3::X,
                axial_fraction: 0.,
            },
            bands: vec![],
            axial_extent_mm: None,
            max_angle_rad: 0.,
            ap_mm: 0.,
            ae_mm: None,
            summary_uses_unresolved: false,
        };
        let gap = preview(&engagement);
        assert!(!gap.partial && gap.loads.is_none() && gap.spindle_utilization.is_none());
        assert_eq!(gap.reason.as_deref(), Some("missing ring evidence"));

        // An observed empty ring supplies clearance evidence.
        engagement.bands.push(EngagementBand {
            axial_mm: [0., 0.25],
            sample_z_mm: 0.125,
            radius_mm: radius,
            radial_mm: [radius; 2],
            slope: Some(0.),
            resolution: BandResolution::Unresolved,
            angles: vec![],
        });
        let air = preview(&engagement);
        assert!(!air.partial);
        assert_eq!(air.loads.unwrap().power_kw, 0.);

        engagement.bands[0].angles.push(AngleInterval {
            start_rad: -0.5,
            end_rad: 0.5,
        });
        engagement.axial_extent_mm = Some([0., 0.25]);
        engagement.max_angle_rad = 1.;
        engagement.ap_mm = 0.25;
        engagement.summary_uses_unresolved = true;
        let sampled = preview(&engagement);
        assert!(sampled.partial && sampled.loads.unwrap().power_kw > 0.);

        engagement.bands[0].radius_mm = radius / 2.;
        let wrong_tool = preview(&engagement);
        assert!(!wrong_tool.partial && wrong_tool.loads.is_none());
        assert!(wrong_tool.reason.unwrap().contains("radius"));
        engagement.bands[0].radius_mm = radius;
        engagement.heading = EngagementHeading::Swing {
            reference: Unit3::X,
        };
        let swing = preview(&engagement);
        assert!(!swing.partial && swing.loads.is_none());
        assert_eq!(swing.reason.as_deref(), Some("rotating tool axis"));
    }
}
