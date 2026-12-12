//! Point and peak queries preserve the sampler's source and coverage.
use crate::{Reading, Report, Sample};

#[derive(Clone, Copy, Debug)]
pub enum Metric {
    PeakResultantForceN,
    MeanTangentialForceN,
    ThrustForceN,
    SpindleUtilization,
    PowerUtilization,
    TorqueUtilization,
    PowerKw,
    TorqueNm,
    DeflectionMm,
    StressMpa,
    MomentNmm,
    MaxChipMm,
    MrrCm3Min,
}

impl Metric {
    /// A missing prediction never supplies a zero for a maximum.
    pub fn value(self, reading: &Reading) -> Option<f64> {
        let load = reading.loads.as_ref()?;
        Some(match self {
            Self::PeakResultantForceN => load.peak_resultant_force_n,
            Self::MeanTangentialForceN => load.mean_tangential_force_n,
            Self::ThrustForceN => load.thrust_force_n,
            Self::SpindleUtilization => reading.spindle_utilization()?,
            Self::PowerUtilization => reading.power_utilization()?,
            Self::TorqueUtilization => reading.torque_utilization()?,
            Self::PowerKw => load.power_kw,
            Self::TorqueNm => load.torque_nm,
            Self::DeflectionMm => load.deflection_mm,
            Self::StressMpa => load.stress_mpa,
            Self::MomentNmm => load.holder_moment_n_mm,
            Self::MaxChipMm => load.max_chip_mm,
            Self::MrrCm3Min => load.mrr_cm3_min,
        })
    }
}

#[derive(Debug)]
pub struct Peak<'a> {
    pub value: f64,
    pub sample: &'a Sample,
}

impl Report {
    /// Maximum among known probes only. Ties keep the earliest witness.
    pub fn peak(&self, metric: Metric) -> Option<Peak<'_>> {
        let mut best: Option<Peak<'_>> = None;
        for sample in &self.samples {
            if let Some(value) = metric.value(&sample.reading)
                && best.as_ref().is_none_or(|peak| value > peak.value)
            {
                best = Some(Peak { value, sample });
            }
        }
        best
    }

    /// Seconds on the snapshot clock. Travel, dwells and end time have no probe.
    pub fn at_time(&self, time_s: f64) -> Option<&Sample> {
        lookup(&self.samples, time_s, |s| s.interval_time_s)
    }

    /// Cumulative lowered tip travel in this report, including travel gaps.
    pub fn at_distance(&self, mm: f64) -> Option<&Sample> {
        lookup(&self.samples, mm, |s| s.interval_distance_mm)
    }

    /// A fraction in [0, 1) of a path's zero-based lowered move.
    /// Unlike a spatial nearest-neighbor query this distinguishes repeated passes.
    pub fn at_move(
        &self,
        path_index: usize,
        lowered_move: usize,
        fraction: f64,
    ) -> Option<&Sample> {
        if !(0.0..1.0).contains(&fraction) {
            return None;
        }
        let target = (path_index, lowered_move);
        let start = self
            .samples
            .partition_point(|s| (s.path_index, s.lowered_move) < target);
        let end = self
            .samples
            .partition_point(|s| (s.path_index, s.lowered_move) <= target);
        let group = &self.samples[start..end];
        let t0 = group.first()?.interval_time_s[0];
        let t1 = group.last()?.interval_time_s[1];
        lookup(group, t0 + (t1 - t0) * fraction, |s| s.interval_time_s)
    }
}

// Half-open supports prevent extrapolation across unsampled gaps.
fn lookup(samples: &[Sample], at: f64, interval: fn(&Sample) -> [f64; 2]) -> Option<&Sample> {
    let sample = samples.get(samples.partition_point(|s| interval(s)[1] <= at))?;
    (interval(sample)[0] <= at).then_some(sample)
}
