//! Project each occupied meridian strip onto the plane normal to travel.
//! Piecewise-linear approximation of the meridian with midpoint tooth lag.
use super::{
    contact::{ordered_arcs, Geometry},
    FeedsError, MillingEdge, PreparedCut,
};
use chipwise_trig::{acos, atan2, cos, sin, tan};
use std::f64::consts::{PI, TAU};

/// A cutting strip in profile order. Axial coordinates increase toward
/// the spindle. For a disc the radii are ordered outward on a bottom face,
/// inward on a top face. Arcs use the same signed convention as Band.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceBand<'a> {
    pub axial_mm: [f64; 2],
    pub radial_mm: [f64; 2],
    /// Radius at the axial (or disc radial) midpoint.
    pub radius_mm: f64,
    /// dr/dz at the sample, absent only on a radial face.
    pub slope: Option<f64>,
    pub arcs: &'a [[f64; 2]],
}

impl PreparedCut {
    pub(super) fn surface(
        &self,
        axial: f64,
        bands: &[SurfaceBand<'_>],
    ) -> Result<Geometry, FeedsError> {
        if !(-1.0..=1.0).contains(&axial) {
            return Err(FeedsError::new("invalid axial travel fraction"));
        }
        if self.profiles.family.geometry == "drill" && axial != -1. {
            return Err(FeedsError::new(
                "drilling requires motion into stock along the axis",
            ));
        }
        let tool = &self.profiles.tool;
        let radius = tool.diameter_mm / 2.;
        let pitch = TAU / f64::from(tool.flutes);
        let lateral = ((1. - axial) * (1. + axial)).sqrt();
        let twist = tan(tool.helix_angle_deg.to_radians()) / radius;
        let reach = tool
            .flute_length_mm
            .unwrap_or(tool.stickout_mm)
            .min(tool.stickout_mm);
        let (mut area, mut projected, mut measure, mut moment, mut thrust, mut max) =
            (0., 0., 0., 0., 0., 0_f64);
        let mut balanced = lateral == 0. && tool.flutes > 1;
        let mut last_z = 0.;
        let mut last_disc = None;
        let mut events = Vec::new();
        for band in bands {
            let [lo, hi] = band.axial_mm;
            let [inner, outer] = band.radial_mm;
            let (dz, dr) = (hi - lo, outer - inner);
            let z = lo.midpoint(hi);
            let r = band.radius_mm;
            let length = chipwise_trig::hypot(dz, dr);
            if !(last_z <= lo && lo <= hi && hi <= reach + 1e-9 && length > 0. && r > 0.)
                || [r, inner, outer]
                    .iter()
                    .any(|v| !(0. ..=radius + 1e-9).contains(v))
                || (dz == 0.) != band.slope.is_none()
                || band.slope.is_some_and(|x| !x.is_finite())
            {
                return Err(FeedsError::new("invalid or overlapping cutting strip"));
            }
            if dz == 0. {
                if (r - inner.midpoint(outer)).abs() > 1e-9
                    || last_disc.is_some_and(|(h, end, direction)| {
                        h == lo && (direction != dr.signum() || (inner - end) * direction < 0.)
                    })
                {
                    return Err(FeedsError::new("invalid radial face bands"));
                }
                last_disc = Some((lo, outer, dr.signum()));
            } else {
                last_disc = None;
            }
            last_z = hi;
            if self.edge != MillingEdge::Profile {
                let tolerance = 1e-8 * radius;
                let matches = if dz == 0. {
                    lo == 0. && dr > 0. && outer <= self.edge_radius_mm(0.)? + tolerance
                } else {
                    (self.edge_radius_mm(lo)? - inner).abs() <= tolerance
                        && (self.edge_radius_mm(z)? - r).abs() <= tolerance
                        && (self.edge_radius_mm(hi)? - outer).abs() <= tolerance
                };
                if !matches {
                    return Err(FeedsError::new("cutting strip differs from prepared tool"));
                }
            }

            // v.n ds = lateral cos(theta) dz - axial dr. Use endpoint
            // differences so a full axial sweep telescopes to the annulus
            // even at a ball tip where the derivative is singular.
            let a = lateral * dz;
            let b = -axial * dr;
            let limit = if b >= a {
                PI
            } else if b <= -a {
                0.
            } else {
                acos(-b / a)
            };
            let mut span = 0.;
            for [start, end] in ordered_arcs(band.arcs)? {
                let (left, right) = (start.max(-limit), end.min(limit));
                if right <= left {
                    continue;
                }
                let width = right - left;
                let integral = 2. * sin(width / 2.) * cos(left.midpoint(right));
                let weight = a * integral + b * width;
                if weight <= 0. {
                    continue;
                }
                span += width;
                projected += weight;
                // Use one radius for both components so cancellation on a
                // grazing ramp cannot turn positive contact into negative area.
                area += weight
                    * if axial == 0. {
                        r
                    } else {
                        inner.midpoint(outer)
                    };
                measure += length * width;
                moment += weight * z;
                thrust += weight * dr.abs() / length;
                max = max.max((a * cos(0_f64.clamp(left, right)) + b) / length);
                add_arc(&mut events, pitch, left, width, z * twist, a, b);
            }
            balanced &= (span - TAU).abs() < 1e-10;
        }
        if projected <= 0. {
            return Err(FeedsError::new(
                "no advancing contact; clearance must be explicit",
            ));
        }
        Ok(Geometry {
            area,
            effective_radius: area / projected,
            mean: projected / measure,
            max,
            centroid: moment / projected,
            peak_ratio: (peak(events) / (projected / pitch)).max(1.),
            // Same half-specific-force estimate as the programmed drill
            // model, weighted by the engaged edge's axial normal.
            thrust_ratio: 0.5 * thrust / projected,
            balanced,
        })
    }
}

// Over a tooth pitch the sum of the chip projections has the form
// c + x cos(phase) + y sin(phase) between entry/exit events. Fold whole
// teeth by the finite cosine sum. Each arc adds at most three pieces.
type Event = (f64, [f64; 3]);
fn add_arc(events: &mut Vec<Event>, pitch: f64, left: f64, width: f64, lag: f64, a: f64, b: f64) {
    let start = (left + lag).rem_euclid(pitch);
    let rest = width % pitch;
    let n = ((width - rest) / pitch).round();
    for (lo, hi, count) in [(0., rest, n + 1.), (rest, pitch, n)] {
        if hi <= lo || count == 0. {
            continue;
        }
        let amp = if count == 1. {
            a
        } else {
            a * sin(count * pitch / 2.) / sin(pitch / 2.)
        };
        for origin in [start, start - pitch] {
            let (l, h) = ((origin + lo).max(0.), (origin + hi).min(pitch));
            if l >= h {
                continue;
            }
            let angle = left - origin + (count - 1.) * pitch / 2.;
            let coeff = [b * count, amp * cos(angle), -amp * sin(angle)];
            events.push((l, coeff));
            events.push((h, coeff.map(|v| -v)));
        }
    }
}

fn peak(mut events: Vec<Event>) -> f64 {
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut c, mut x, mut y, mut best) = (0., 0., 0., 0_f64);
    for pair in events.windows(2) {
        let (lo, [dc, dx, dy]) = pair[0];
        c += dc;
        x += dx;
        y += dy;
        let hi = pair[1].0;
        if hi <= lo {
            continue;
        }
        let value = |t| c + x * cos(t) + y * sin(t);
        best = best.max(value(lo)).max(value(hi));
        let t = atan2(y, x).rem_euclid(TAU);
        if (lo..=hi).contains(&t) {
            best = best.max(c + chipwise_trig::hypot(x, y));
        }
    }
    best
}
