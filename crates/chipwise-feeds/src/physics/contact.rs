use super::{Band, PreparedCut};
use crate::{engine, FeedsError};
use chipwise_trig::{asin, atan2, cos, sin, tan};
use std::f64::consts::{FRAC_PI_2 as HALF_PI, PI, TAU};

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub area: f64,
    pub effective_radius: f64,
    pub mean: f64,
    pub max: f64,
    pub centroid: f64,
    pub peak_ratio: f64,
    pub thrust_ratio: f64,
    pub balanced: bool,
}

impl PreparedCut {
    fn check_height(&self, [lo, hi]: [f64; 2]) -> Result<(), FeedsError> {
        let tool = &self.profiles.tool;
        let length = tool
            .flute_length_mm
            .unwrap_or(tool.stickout_mm)
            .min(tool.stickout_mm);
        if !(0.0 <= lo && lo < hi && hi <= length) {
            return Err(FeedsError::new("band outside exposed cutting length"));
        }
        Ok(())
    }

    pub(super) fn wall(&self, width: f64, depth: f64) -> Result<Geometry, FeedsError> {
        if self.edge != super::MillingEdge::Cylinder {
            return Err(FeedsError::new(
                "profiled cutting edges require axial contact bands",
            ));
        }
        self.check_height([0.0, depth])?;
        let tool = &self.profiles.tool;
        let immersion = width / tool.diameter_mm;
        if !(0.0 < immersion && immersion <= 1.0) {
            return Err(FeedsError::new("wall width outside (0, diameter]"));
        }
        let angle = 2.0 * asin(immersion.sqrt());
        let lag = 2.0 * depth * tan(tool.helix_angle_deg.to_radians()) / tool.diameter_mm;
        Ok(Geometry {
            area: width * depth,
            effective_radius: tool.diameter_mm / 2.,
            mean: 2.0 * immersion / angle,
            max: if immersion >= 0.5 {
                1.0
            } else {
                2.0 * (immersion * (1.0 - immersion)).sqrt()
            },
            centroid: depth / 2.0,
            thrust_ratio: 0.,
            balanced: false,
            peak_ratio: engine::peak_ratio(tool.flutes, angle, lag),
        })
    }

    pub(super) fn bands(&self, bands: &[Band<'_>]) -> Result<Geometry, FeedsError> {
        let tool = &self.profiles.tool;
        if matches!(
            self.edge,
            super::MillingEdge::Profile | super::MillingEdge::Drill { .. }
        ) {
            return Err(FeedsError::new("cutting surface geometry is required"));
        }
        let radius = tool.diameter_mm / 2.0;
        let twist = tan(tool.helix_angle_deg.to_radians()) / radius;
        let pitch = TAU / f64::from(tool.flutes);
        let mut last = 0.0;
        let (mut projected, mut measure, mut moment, mut max) = (0.0, 0.0, 0.0, 0.0_f64);
        let mut waves = Vec::new();
        let mut area = 0.;
        for band in bands {
            let [lo, hi] = band.z_from_tip_mm;
            self.check_height([lo, hi])?;
            if lo < last {
                return Err(FeedsError::new("overlapping or unordered axial bands"));
            }
            last = hi;
            let height = hi - lo;
            let strip = self.strip(lo, hi);
            for [a, b] in leading(band.arcs)? {
                let span = b - a;
                // Normal chip thickness scales by dz/ds. The extra edge
                // length cancels this factor in force and removed volume.
                let integral = 2.0 * sin(span / 2.0) * cos((a + b) / 2.0);
                let weight = height * integral;
                area += strip.radius_integral * integral;
                projected += weight;
                measure += strip.length * span;
                moment += weight * (lo + height / 2.0);
                max = max.max(strip.max_radial_normal * cos(0.0_f64.clamp(a, b)));
                waves.push(Wave::new(a, span, lo, height, twist, pitch));
            }
        }
        if projected <= 0.0 || !projected.is_finite() {
            return Err(FeedsError::new(
                "no leading contact; clearance must be explicit",
            ));
        }
        Ok(Geometry {
            area,
            effective_radius: area / projected,
            mean: projected / measure,
            max,
            centroid: moment / projected,
            thrust_ratio: 0.,
            balanced: false,
            peak_ratio: (peak(&waves, pitch) / (projected / pitch)).max(1.0),
        })
    }
}

// Split at the rear seam before checking overlap, including on the trailing half.
pub(super) fn ordered_arcs(arcs: &[[f64; 2]]) -> Result<Vec<[f64; 2]>, FeedsError> {
    if arcs.is_empty() {
        return Err(FeedsError::new("empty contact band"));
    }
    let mut sorted = Vec::new();
    for &[a, b] in arcs {
        if !((-TAU..=TAU).contains(&a) && a < b && b - a <= TAU) {
            return Err(FeedsError::new(
                "expected increasing arc of at most one turn",
            ));
        }
        let shift = if a < -PI {
            TAU
        } else if a >= PI {
            -TAU
        } else {
            0.0
        };
        let (start, end) = (a + shift, b + shift);
        sorted.push([start, end.min(PI)]);
        if end > PI {
            sorted.push([-PI, end - TAU]);
        }
    }
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for [a, b] in sorted {
        if let Some(last) = merged.last_mut() {
            if a < last[1] {
                return Err(FeedsError::new("overlapping contact arcs"));
            }
            if a == last[1] {
                last[1] = b;
                continue;
            }
        }
        merged.push([a, b]);
    }
    Ok(merged)
}

fn leading(arcs: &[[f64; 2]]) -> Result<Vec<[f64; 2]>, FeedsError> {
    Ok(ordered_arcs(arcs)?
        .into_iter()
        .filter_map(|[a, b]| {
            let (lo, hi) = (a.max(-HALF_PI), b.min(HALF_PI));
            (lo < hi).then_some([lo, hi])
        })
        .collect())
}

// Sum cos(theta) over teeth in one arc. Fold to a tooth pitch so even
// long helical bands need only two sinusoidal pieces and four events.
struct Wave {
    start: f64,
    split: f64,
    height: f64,
    lag: f64,
    integral: f64,
    pieces: [(f64, f64); 2],
}

impl Wave {
    fn new(a: f64, span: f64, z: f64, height: f64, twist: f64, pitch: f64) -> Self {
        // Derive count and remainder together. A quotient rounded up
        // to an integer must not double-count the last pitch.
        let split = span % pitch;
        let n = ((span - split) / pitch).round();
        let harmonic = |count: f64| {
            let amp = if count <= 1.0 {
                count
            } else {
                sin(count * pitch / 2.0) / sin(pitch / 2.0)
            };
            (amp, a + (count - 1.0) * pitch / 2.0)
        };
        let lag = height * twist;
        Self {
            start: (a + z * twist).rem_euclid(pitch),
            split,
            height,
            lag: if lag <= 1e-10 * pitch.min(span) {
                0.0
            } else {
                lag
            },
            integral: 2.0 * sin(span / 2.0) * cos(a + span / 2.0),
            pieces: [harmonic(n + 1.0), harmonic(n)],
        }
    }

    fn tooth(&self, x: f64) -> (f64, f64) {
        let (amp, offset) = self.pieces[usize::from(x >= self.split)];
        (amp * cos(x + offset), -amp * sin(x + offset))
    }

    // Integrate the window ending at x. Whole pitches have constant area.
    fn value(&self, x: f64, pitch: f64) -> f64 {
        let width = self.lag % pitch;
        let mut area = ((self.lag - width) / pitch).round() * self.integral;
        for end in [x, x + pitch] {
            for (lo, hi, (amp, phase)) in [
                (0.0, self.split, self.pieces[0]),
                (self.split, pitch, self.pieces[1]),
            ] {
                let a = (end - hi).max(0.0);
                let b = (end - lo).min(width);
                if b > a {
                    area += 2.0 * amp * sin((b - a) / 2.0) * cos(end - (a + b) / 2.0 + phase);
                }
            }
        }
        self.height * area / self.lag
    }
}

fn peak(waves: &[Wave], pitch: f64) -> f64 {
    let mut events = vec![0.0, pitch];
    for w in waves {
        for x in [w.start, w.start + w.split] {
            events.extend([x % pitch, (x + w.lag % pitch) % pitch]);
        }
    }
    events.sort_by(f64::total_cmp);
    let mut best = 0.0_f64;
    for pair in events.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        let mid = (lo + hi) / 2.0;
        if mid <= lo || mid >= hi {
            continue;
        }
        // Between events, the derivative is a sinusoid. The derivative
        // of a helical integral is the difference at its two ends.
        let (mut slope, mut curvature) = (0.0, 0.0);
        for w in waves {
            let x = (mid - w.start).rem_euclid(pitch);
            let (a, da) = w.tooth(x);
            if w.lag == 0.0 {
                slope += w.height * da;
                curvature -= w.height * a;
            } else {
                let (b, db) = w.tooth((x - w.lag % pitch).rem_euclid(pitch));
                slope += (a - b) * w.height / w.lag;
                curvature += (da - db) * w.height / w.lag;
            }
        }
        let station = mid + atan2(slope, -curvature);
        for t in [lo, hi, station] {
            if t < lo || t > hi {
                continue;
            }
            let mut sum = 0.0;
            for w in waves {
                sum += if w.lag == 0.0 {
                    // Evaluate both one-sided limits without counting an
                    // exiting and entering flute together at a jump.
                    let (v, d) = w.tooth((mid - w.start).rem_euclid(pitch));
                    w.height * (v * cos(t - mid) + d * sin(t - mid))
                } else {
                    w.value((t - w.start).rem_euclid(pitch), pitch)
                };
            }
            best = best.max(sum);
        }
    }
    best
}
