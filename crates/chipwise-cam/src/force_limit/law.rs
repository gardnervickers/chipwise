//! Phase-synchronous cutting-force envelope for flat end mills.
//!
//! Freeze the sampled stock at a pose. Model equal-pitch, straight side edges
//! and radial end edges. The native feeds profile supplies the tangential
//! specific cutting force (using its maximum size-effect correction) and the
//! normal/tangential force ratio. On the wall the normal is radial; on the
//! end face it is axial. This extension to the end face is an assumption, not
//! a fitted thrust law. Add force magnitudes at coincident tooth phases by the
//! triangle inequality. The result bounds the vector resultant within this
//! sampled model without assuming that opposing forces cancel. Edge/rubbing
//! forces, speed dependence, runout, helix phase, dynamics and centre-web
//! geometry are outside this model.

use crate::{Job, Operation};
use chipwise_engagement::ContactSector;
use chipwise_feeds::engine::RESULTANT_FORCE_FACTOR;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeakForceLaw {
    model: &'static str,
    material: String,
    machine: String,
    tool_id: String,
    pub flutes: usize,
    radius_mm: f64,
    flute_length_mm: f64,
    specific_cutting_force_ceiling_n_per_mm2: f64,
    resultant_force_factor: f64,
    profile_minimum_chipload_mm: f64,
    plunge_rate_scale: f64,
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.
}

fn quantity(record: &Value, key: &str) -> Result<f64, String> {
    record[key]
        .as_f64()
        .filter(|v| positive(*v))
        .ok_or_else(|| format!("Peak-force model needs a positive {key}"))
}

impl PeakForceLaw {
    /// Use the validated calculator request for the selected, generated cut.
    pub fn for_operation(job: &Job, op: &Operation, tool: &Value) -> Result<Self, String> {
        if op.kind != "roughing"
            || tool["type"] != "end_mill"
            || !(tool["corner_radius"].is_null() || tool["corner_radius"].as_f64() == Some(0.))
        {
            return Err("Peak force requires roughing with a flat end mill".into());
        }
        let cut = op
            .calculated
            .as_ref()
            .ok_or("Missing calculated cutting data")?;
        let inputs = &cut["forceInputs"];
        let tool_id = tool["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Missing force-model tool ID")?;
        if inputs["material"].as_str() != Some(job.material.as_str())
            || inputs["machine"].as_str()
                != Some(chipwise_tools::canonical_machine_id(&job.machine))
            || inputs["toolId"].as_str() != Some(tool_id)
            || cut["tool"].as_str() != Some(tool_id)
        {
            return Err(
                "Missing or inconsistent material, machine or tool provenance for peak force"
                    .into(),
            );
        }
        // (kW / (cm³/min)) * 60000 = N/mm². This converts specific energy
        // to force per unit uncut chip area without a speed or rim-radius proxy.
        let kc = quantity(inputs, "specificEnergyCeilingKwPerCm3Min")? * 60_000.;
        if !positive(kc) {
            return Err("Specific cutting force is outside the supported range".into());
        }
        let flutes = tool["flutes"]
            .as_u64()
            .filter(|n| (1..=32).contains(n))
            .ok_or("Peak force requires an explicit flute count between 1 and 32")?
            as usize;
        Ok(Self {
            model: "flat-end-mill-phase-resultant-envelope-v1",
            material: job.material.clone(),
            machine: inputs["machine"].as_str().unwrap().to_owned(),
            tool_id: tool_id.to_owned(),
            flutes,
            radius_mm: quantity(tool, "diameter")? / 2.,
            flute_length_mm: quantity(tool, "flute_length")?,
            specific_cutting_force_ceiling_n_per_mm2: kc,
            resultant_force_factor: RESULTANT_FORCE_FACTOR,
            profile_minimum_chipload_mm: quantity(inputs, "profileMinimumChiploadMm")?,
            plunge_rate_scale: quantity(inputs, "plungeRateScale")?,
        })
    }

    /// Peak envelope for unit feed per tooth (N/mm). The sparse sector field
    /// starts at -180° relative to lateral feed; omitted sectors are clear.
    /// `lateral` and `down` are the XY and tool-inward components of unit travel.
    pub fn load_per_tooth_mm(
        &self,
        sectors: &[ContactSector],
        lateral: f64,
        down: f64,
    ) -> Result<f64, String> {
        if !(1..=32).contains(&self.flutes)
            || !lateral.is_finite()
            || !down.is_finite()
            || lateral < 0.
            || down < 0.
            || lateral.hypot(down) > 1. + 1e-12
        {
            return Err("Invalid cutting direction for peak force".into());
        }
        let Some(first) = sectors.first() else {
            return Ok(0.);
        };
        let cells = (360. / (first.end_deg - first.start_deg)).round();
        if !(12. ..=3600.).contains(&cells) {
            return Err(
                "Peak force requires regular engagement sectors between 0.1 and 30 degrees".into(),
            );
        }
        let cells = cells as usize;
        let width = 360. / cells as f64;
        // Tile one tooth pitch on the common angular lattice. An edge spans
        // one or more phase cells when tooth pitch is not a multiple of width.
        let mut gcd = cells;
        let mut rem = self.flutes;
        while rem != 0 {
            (gcd, rem) = (rem, gcd % rem);
        }
        let pitch_cells = cells / gcd;
        let sector_cells = self.flutes / gcd;
        let mut simultaneous = vec![0.; pitch_cells];
        let mut prev = None;
        for s in sectors {
            let i = ((s.start_deg + 180.) / width).round() as usize;
            let start = i as f64 * width - 180.;
            let end = (i as f64 + 1.) * width - 180.;
            if !s.start_deg.is_finite()
                || !s.end_deg.is_finite()
                || i >= cells
                || (s.start_deg - start).abs() > 1e-7
                || (s.end_deg - end).abs() > 1e-7
                || prev.is_some_and(|p| i <= p)
                || !s.depth_mm.is_finite()
                || !(0. ..=self.flute_length_mm * (1. + 1e-9)).contains(&s.depth_mm)
                || !s.projected_area_mm2_per_rad.is_finite()
                || !(0. ..=0.5 * self.radius_mm.powi(2) * (1. + 1e-9))
                    .contains(&s.projected_area_mm2_per_rad)
                || !s.swept_area_mm2_per_rad.is_finite()
                || s.swept_area_mm2_per_rad < 0.
            {
                return Err("Invalid or inconsistent flat-cutter engagement sector".into());
            }
            prev = Some(i);
            // At the flank h/fz = lateral*cos(theta); maximize it on this bin.
            let cosine = 0_f64.clamp(start, end).to_radians().cos().max(0.);
            let flank = s.depth_mm * lateral * cosine;
            // The end chip thickness is fz*down. Its section requires the
            // engaged radial LENGTH w, while projected area/radian = ∫r dr.
            // The innermost interval [0,w] minimizes that moment for any set
            // of length w, giving w <= sqrt(2*area). Equality for a full face.
            let end_width = (2. * s.projected_area_mm2_per_rad)
                .sqrt()
                .min(self.radius_mm);
            let section_per_fz = flank + end_width * down;
            if s.swept_area_mm2_per_rad > 0. && section_per_fz == 0. {
                return Err("Flat side and end edges do not account for positive removal".into());
            }
            for k in 0..sector_cells {
                simultaneous[(i * sector_cells + k) % pitch_cells] += section_per_fz;
            }
        }
        let peak = simultaneous.into_iter().fold(0., f64::max)
            * self.specific_cutting_force_ceiling_n_per_mm2
            * self.resultant_force_factor;
        peak.is_finite()
            .then_some(peak)
            .ok_or_else(|| "Peak cutting load overflow".into())
    }

    pub fn peak_n(
        &self,
        load_per_tooth_mm: f64,
        feed_mm_min: f64,
        rpm: f64,
    ) -> Result<f64, String> {
        if !(1..=32).contains(&self.flutes)
            || !positive(rpm)
            || !positive(feed_mm_min)
            || !load_per_tooth_mm.is_finite()
            || load_per_tooth_mm < 0.
        {
            return Err(
                "Peak force needs positive modal feed/rpm and a finite nonnegative load".into(),
            );
        }
        let peak = load_per_tooth_mm * (feed_mm_min / rpm / self.flutes as f64);
        peak.is_finite()
            .then_some(peak)
            .ok_or_else(|| "Peak cutting force overflow".into())
    }

    /// Minimum schedulable cutting feed from the profile's recommended chip
    /// range, rounded up to a positive controller feed. It is a programming
    /// floor; actual local chip thickness also depends on engagement.
    pub fn minimum_feed_mm_min(&self, rpm: f64, decimals: usize) -> Result<f64, String> {
        self.programmable_floor(self.flutes as f64, rpm, decimals)
    }

    /// Native end-mill entry convention uses rpm * chipload * plunge rate
    /// scale, independent of flute count (chipwise_feeds::engine).
    pub fn minimum_entry_feed_mm_min(&self, rpm: f64, decimals: usize) -> Result<f64, String> {
        self.programmable_floor(self.plunge_rate_scale, rpm, decimals)
    }

    pub(super) fn profile_floor(&self, rpm: f64, entry: bool) -> Result<f64, String> {
        let factor = if entry {
            self.plunge_rate_scale
        } else {
            self.flutes as f64
        };
        self.raw_floor(factor, rpm)
    }

    fn raw_floor(&self, factor: f64, rpm: f64) -> Result<f64, String> {
        let floor = rpm * self.profile_minimum_chipload_mm * factor;
        if !(1..=32).contains(&self.flutes) || !positive(rpm) || !positive(floor) {
            return Err(
                "Force scheduling needs a running spindle and positive profile feed".into(),
            );
        }
        Ok(floor)
    }

    fn programmable_floor(&self, factor: f64, rpm: f64, decimals: usize) -> Result<f64, String> {
        if !(2..=9).contains(&decimals) {
            return Err(
                "Force scheduling needs a running spindle and supported post precision".into(),
            );
        }
        let floor = self.raw_floor(factor, rpm)?;
        let scale = 10_f64.powi(decimals as i32);
        let ticks = (floor * scale).floor().max(1.);
        if ticks >= (1_u64 << 53) as f64 {
            return Err("Profile minimum cutting feed is outside the programmable range".into());
        }
        Ok(if ticks / scale < floor {
            ticks + 1.
        } else {
            ticks
        } / scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(flutes: usize) -> PeakForceLaw {
        let op = Operation {
            kind: "roughing".into(),
            calculated: Some(json!({
                "tool": "test", "forceInputs": {
                    "toolId": "test", "machine": "generic-mill", "material": "aluminum",
                    "specificEnergyCeilingKwPerCm3Min": 0.025,
                    "profileMinimumChiploadMm": 0.012345, "plungeRateScale": 0.5
                }
            })),
            ..Operation::default()
        };
        let tool =
            json!({"type":"end_mill", "id":"test", "diameter":6,"flute_length":8,"flutes":flutes});
        PeakForceLaw::for_operation(&Job::default(), &op, &tool).unwrap()
    }

    fn sector(i: usize, count: usize, depth: f64, face: f64) -> ContactSector {
        let width = 360. / count as f64;
        ContactSector {
            start_deg: -180. + i as f64 * width,
            end_deg: -180. + (i + 1) as f64 * width,
            depth_mm: depth,
            projected_area_mm2_per_rad: face,
            swept_area_mm2_per_rad: 0.,
        }
    }

    // 0.025 kW/(cm³/min) = 1500 N/mm², checked independently of the converter.
    fn load_n(chip_section_mm2: f64) -> f64 {
        1500. * chip_section_mm2 * f64::hypot(1., 0.4)
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-10 * b.abs().max(1.), "{a} vs {b}");
    }

    #[test]
    fn full_slot_peaks_when_one_of_two_teeth_advances_head_on() {
        let law = fixture(2);
        // 180° of stock, local axial depth 2 mm, rigid tooth feed 0.05 mm.
        let slot: Vec<_> = (12..36).map(|i| sector(i, 48, 2., 0.)).collect();
        let slope = law.load_per_tooth_mm(&slot, 1., 0.).unwrap();
        close(
            law.peak_n(slope, 1000., 10_000.).unwrap(),
            load_n(2. * 0.05),
        );
        close(
            law.peak_n(slope, 500., 10_000.).unwrap(),
            load_n(2. * 0.025),
        );
        close(
            law.peak_n(slope, 1000., 20_000.).unwrap(),
            load_n(2. * 0.025),
        );
        assert_eq!(law.load_per_tooth_mm(&[], 1., 0.).unwrap(), 0.);
    }

    #[test]
    fn full_plunge_loads_every_radial_edge_at_once() {
        // A full end face at R=3 has projected area of 4.5 mm² per radian.
        // End chip area per tooth = R * axial advance per tooth.
        for flutes in [1, 3, 5] {
            let law = fixture(flutes);
            let face: Vec<_> = (0..12).map(|i| sector(i, 12, 0., 4.5)).collect();
            let slope = law.load_per_tooth_mm(&face, 0., 1.).unwrap();
            close(slope, load_n(3. * flutes as f64));
            close(
                law.peak_n(slope, 300., 6000.).unwrap(),
                load_n(3. * 300. / 6000.),
            );
        }
    }

    #[test]
    fn phases_add_overlapping_teeth_only_and_resolve_mixed_entry() {
        let law = fixture(4);
        // At 0 and 90 degrees two teeth meet the central 2 mm of face. A
        // third patch at 30 degrees belongs to a different simultaneous phase.
        let patches = [
            sector(6, 12, 2., 2.),
            sector(7, 12, 0., 2.),
            sector(9, 12, 0., 2.),
        ];
        close(law.load_per_tooth_mm(&patches, 0., 1.).unwrap(), load_n(4.));
        // At 0 degrees: 2 mm wall x lateral component 0.8, plus both
        // simultaneously engaged 2 mm end edges x inward component 0.6.
        close(
            law.load_per_tooth_mm(&patches, 0.8, 0.6).unwrap(),
            load_n(2. * 0.8 + 4. * 0.6),
        );
        // Sector endpoints that touch represent successive half-open phase bins.
        let consecutive = [sector(6, 12, 0., 2.), sector(10, 12, 0., 2.)];
        close(
            law.load_per_tooth_mm(&consecutive, 0., 1.).unwrap(),
            load_n(2.),
        );
    }

    #[test]
    fn floors_use_profile_lower_chipload_and_entry_convention_on_post_grid() {
        let law = fixture(3);
        close(law.minimum_feed_mm_min(1000., 2).unwrap(), 37.04);
        close(law.minimum_entry_feed_mm_min(1000., 2).unwrap(), 6.18);
        close(law.minimum_entry_feed_mm_min(0.01, 2).unwrap(), 0.01);
        assert!(law.minimum_feed_mm_min(0., 3).is_err());
        assert!(law.minimum_feed_mm_min(10., 42).is_err());
    }

    #[test]
    fn selects_generated_material_and_rejects_missing_or_mismatched_profile() {
        let default_job = Job::default();
        let library = crate::cutting::default_library();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "em6")
            .unwrap();
        let mut job = default_job;
        let mut coefficients = Vec::new();
        for material in ["aluminum", "steel_1018"] {
            job.material = material.to_owned();
            let mut cut = crate::cutting::calculate(
                material,
                &job.machine,
                tool,
                &json!({"kind":"roughing","floor_z_mm":-1.}),
            )
            .unwrap();
            cut["tool"] = tool["id"].clone();
            let op = Operation {
                kind: "roughing".into(),
                calculated: Some(cut),
                ..Operation::default()
            };
            let law = PeakForceLaw::for_operation(&job, &op, tool).unwrap();
            assert_eq!(law.material, material);
            coefficients.push(law.specific_cutting_force_ceiling_n_per_mm2);
            let mut other = tool.clone();
            other["id"] = json!("other");
            assert!(PeakForceLaw::for_operation(&job, &op, &other).is_err());
            let mut unsupported = tool.clone();
            unsupported["corner_radius"] = json!(0.3);
            assert!(PeakForceLaw::for_operation(&job, &op, &unsupported).is_err());
            let mut sparse = tool.clone();
            sparse.as_object_mut().unwrap().remove("flutes");
            assert!(PeakForceLaw::for_operation(&job, &op, &sparse).is_err());
        }
        assert!(coefficients[1] > coefficients[0]);
        let stale = Operation {
            kind: "roughing".into(),
            calculated: Some(json!({"tool":"em6"})),
            ..Operation::default()
        };
        assert!(PeakForceLaw::for_operation(&job, &stale, tool).is_err());
    }

    #[test]
    fn corrupt_fields_and_unsupported_directions_fail_closed() {
        let law = fixture(2);
        assert!(law.load_per_tooth_mm(&[], 1., 1.).is_err());
        let mut s = sector(2, 12, 1., 10.);
        assert!(law.load_per_tooth_mm(&[s.clone()], 0., 1.).is_err());
        s.projected_area_mm2_per_rad = 0.;
        s.start_deg = f64::INFINITY;
        assert!(
            law.load_per_tooth_mm(&[sector(0, 12, 1., 0.), s], 1., 0.)
                .is_err()
        );
        let duplicate = sector(7, 12, 1., 0.);
        assert!(
            law.load_per_tooth_mm(&[duplicate.clone(), duplicate], 1., 0.)
                .is_err()
        );
    }
}
