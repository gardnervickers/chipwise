//! Each probe represents its half-open interval on the stock clock.
//! Explicit air contributes zero load. Gaps have no weight.
use crate::{Metric, Report, Sample};
use serde::Serialize;

#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub cutting_s: f64,
    pub air_s: f64,
    pub unknown_s: f64,
    /// Seconds above spindle capacity, counting simultaneous power and torque excess once.
    pub overload_duration_s: Option<f64>,
    pub spindle_pct: Option<Statistics>,
    pub force_n: Option<Statistics>,
}

/// Population statistics over sampled feed time, including air cuts.
#[derive(Debug, Serialize)]
pub struct Statistics {
    pub peak: f64,
    pub mean: f64,
    pub std_dev: f64,
    pub p95: f64,
}

fn duration(sample: &Sample) -> f64 {
    let [start, end] = sample.interval_time_s;
    end - start
}

impl Report {
    // Strict aggregates require a value for every represented interval.
    fn weighted(&self, metric: Metric) -> impl Iterator<Item = Option<(f64, f64)>> + '_ {
        self.samples.iter().map(move |sample| {
            let dt = duration(sample);
            let value = metric.value(&sample.reading)?;
            (dt > 0. && dt.is_finite() && value.is_finite()).then_some((value, dt))
        })
    }

    fn maximum(&self, metric: Metric) -> Option<f64> {
        let mut values = self.weighted(metric);
        let (first, _) = values.next()??;
        values.try_fold(first, |best, row| Some(best.max(row?.0)))
    }

    /// Unlike `peak`, these whole-report checks refuse partial coverage.
    pub fn peak_force_n(&self) -> Option<f64> {
        self.maximum(Metric::PeakResultantForceN)
    }

    pub fn peak_spindle_pct(&self) -> Option<f64> {
        self.maximum(Metric::SpindleUtilization).map(|v| 100. * v)
    }

    /// Time strictly above a threshold in the metric's own units.
    pub fn duration_above(&self, metric: Metric, threshold: f64) -> Option<f64> {
        if !threshold.is_finite() || self.samples.is_empty() {
            return None;
        }
        self.weighted(metric).try_fold(0., |sum, row| {
            let (value, dt) = row?;
            Some(if value > threshold { sum + dt } else { sum })
        })
    }

    pub fn overload_duration_s(&self) -> Option<f64> {
        self.duration_above(Metric::SpindleUtilization, 1.)
    }

    /// Time-weighted inverse CDF. The smallest observed value covering the
    /// requested percentage of feed time. 0 and 100 select the extrema.
    pub fn percentile(&self, metric: Metric, percent: f64) -> Option<f64> {
        if !(0.0..=100.).contains(&percent) {
            return None;
        }
        let mut rows = self.weighted(metric).collect::<Option<Vec<_>>>()?;
        quantile(&mut rows, percent)
    }

    pub fn statistics(&self, metric: Metric) -> Option<Statistics> {
        self.scaled_statistics(metric, 1.)
    }

    fn scaled_statistics(&self, metric: Metric, scale: f64) -> Option<Statistics> {
        let mut rows = self.weighted(metric).collect::<Option<Vec<_>>>()?;
        let p95 = quantile(&mut rows, 95.)? * scale;
        let peak = rows.last()?.0 * scale;
        // Weighted Welford update avoids subtracting two large second moments.
        let (mut mean, mut m2, mut time) = (0., 0., 0.);
        for (value, dt) in rows {
            let x = value * scale;
            let delta = x - mean;
            time += dt;
            mean += delta * (dt / time);
            m2 += dt * delta * (x - mean);
        }
        Some(Statistics {
            peak,
            mean,
            std_dev: (m2 / time).sqrt(),
            p95,
        })
    }

    pub fn summary(&self) -> Summary {
        let mut result = Summary {
            force_n: self.statistics(Metric::PeakResultantForceN),
            spindle_pct: self.scaled_statistics(Metric::SpindleUtilization, 100.),
            overload_duration_s: self.overload_duration_s(),
            ..Default::default()
        };
        for sample in &self.samples {
            let seconds = duration(sample);
            match sample.reading.coverage {
                "resolved" => result.cutting_s += seconds,
                "air" => result.air_s += seconds,
                _ => result.unknown_s += seconds,
            }
        }
        result
    }

    /// Include computed statistics in a JSON export without copying samples.
    pub fn with_summary(&self) -> impl Serialize + '_ {
        #[derive(Serialize)]
        struct Export<'a> {
            summary: Summary,
            #[serde(flatten)]
            report: &'a Report,
        }
        Export {
            summary: self.summary(),
            report: self,
        }
    }
}

fn quantile(rows: &mut [(f64, f64)], percent: f64) -> Option<f64> {
    rows.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let max = rows.last()?.0;
    if percent == 100. {
        return Some(max);
    }
    let target = rows.iter().map(|row| row.1).sum::<f64>() * (percent / 100.);
    let mut elapsed = 0.;
    for &(value, dt) in rows.iter() {
        elapsed += dt;
        if elapsed >= target {
            return Some(value);
        }
    }
    Some(max)
}
