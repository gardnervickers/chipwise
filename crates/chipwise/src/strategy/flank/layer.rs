//! Multi-layer contact proposals for nonincreasing walls.
use super::{
    Cut, Limits, MAX_CUTS, Mode, Refusal, at, count, schedule, schedule_above_floor, shallowest,
    validate,
};
use chipwise_cutter::Cutter;
use chipwise_cutter::CutterShape;

/// Contact choice below the first layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LowerLayers {
    /// Only the top layer may tilt.
    Upright,
    /// Keep deeper strokes upright. Tilt only where the entire shank
    /// starts above the wall, plus a vertical reserve.
    Above {
        /// Positive vertical separation from the top of stock (mm).
        margin: f64,
    },
}

/// Place the minimum number of layers under a given stepdown.
/// Every option cuts from the top down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Division {
    /// Spread the depth equally.
    Equal,
    /// Use the full stepdown first, leaving the remainder at the floor.
    DeepTop,
    /// Clear the remainder first, leaving full steps down to the floor.
    DeepBottom,
}

/// Vertical splitting and upper stock reserve, in section coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Layering {
    /// Where to place layer boundaries.
    pub division: Division,
    /// Maximum vertical thickness per layer (mm).
    pub stepdown: f64,
    /// Maximum neck and shank diameter below the holder (mm).
    pub shank_diameter: f64,
    /// Minimum height above each layer floor for inclined contacts (mm).
    pub tilt_clearance: f64,
    /// Upper wall's maximum horizontal stock plus uncertainty (mm).
    /// This must include whatever material the previous layer could leave.
    pub protected: f64,
    /// Allowed contacts on lower layers.
    pub lower: LowerLayers,
}

/// Propose horizontal sections, top first, for a flat end mill with a
/// cylindrical shank no wider than its cutting diameter. Each inner list
/// uses the same convention as [schedule]. The top uses `top_mode`.
///
/// Each layer assumes its predecessors have been fully traversed and have
/// left at most `protected` stock. Feed each operation the actual incoming
/// stock. Check motion, retained stock, shank, holder and links through the
/// ordinary chain. This section calculation alone cannot establish clearance.
/// Cutting above a layer can remove some of the previous layer's allowance
/// down to `limits.leave_min`. Width is horizontal, not an engagement angle.
/// Lower layers require a valid upright schedule. The shallowest draft
/// above the layer bounds the loss of clearance as the tool extends up.
/// A vertical facet conservatively rules out lower tilt.
pub fn schedule_layers(
    profile: &[(f64, f64)],
    outer: f64,
    cutter: &Cutter,
    limits: Limits,
    top_mode: Mode,
    settings: Layering,
) -> Result<Vec<Vec<Cut>>, Refusal> {
    validate(profile)?;
    let Layering {
        division,
        stepdown,
        shank_diameter,
        protected,
        lower,
        tilt_clearance,
    } = settings;
    let CutterShape::Flat { diameter } = cutter.shape() else {
        return Err(Refusal::Tool);
    };
    if !shank_diameter.is_finite() || shank_diameter <= 0. || shank_diameter > *diameter {
        return Err(Refusal::Shank);
    }
    if matches!(lower, LowerLayers::Above { margin } if !margin.is_finite() || margin <= 0.) {
        return Err(Refusal::Limits);
    }
    if !stepdown.is_finite()
        || stepdown <= 0.
        || !protected.is_finite()
        || protected < limits.leave_max
    {
        return Err(Refusal::Limits);
    }
    let floor = profile[0].0;
    let top = profile.last().unwrap().0;
    let n = count(top - floor, stepdown)?;
    if n == 1 {
        return schedule_above_floor(profile, outer, cutter, limits, top_mode, tilt_clearance)
            .map(|s| vec![s]);
    }
    if protected - limits.leave_min > limits.width {
        return Err(Refusal::Limits);
    }
    let depth = (top - floor) / n as f64;
    let mut layers = Vec::with_capacity(n);
    let mut total = 0;
    let mut upper = top;
    let mut upper_draft = f64::INFINITY;
    for i in (0..n).rev() {
        let z = match division {
            _ if i == 0 => floor,
            Division::Equal => floor + i as f64 * depth,
            Division::DeepTop => top - (n - i) as f64 * stepdown,
            Division::DeepBottom => floor + i as f64 * stepdown,
        };
        if !(z < upper) || upper - z > stepdown + 16. * f64::EPSILON * stepdown {
            return Err(Refusal::Resolution);
        }
        let first = profile.partition_point(|p| p.0 <= z);
        let last = profile.partition_point(|p| p.0 < upper);
        let mut section = vec![(z, at(profile, z))];
        section.extend_from_slice(&profile[first..last]);
        section.push((upper, at(profile, upper)));
        let d = upper_draft.min(-shallowest(&section));
        let cuts = if upper == top {
            schedule_above_floor(&section, outer, cutter, limits, top_mode, tilt_clearance)?
        } else {
            // All subsequent layers use the same upper stock reserve,
            // regardless of which candidate won the preceding layer.
            let upright = schedule(&section, outer, cutter, limits, Mode::Levels)?;
            let clear = |cuts: &[Cut]| {
                cuts.iter().all(|c| {
                    if c.slope != 0. {
                        return true;
                    }
                    // The inner edge of a vertical shank is closest to a
                    // nonincreasing wall where its flute ends.
                    let start = c.z + cutter.flute_length();
                    start.is_finite() && (start > top || c.y > at(profile, start) + protected)
                })
            };
            let proposal = match lower {
                LowerLayers::Above { margin } if d > 0. => {
                    let pivot =
                        (top + margin - cutter.flute_length() / chipwise_trig::hypot(d, 1.)).max(z);
                    (pivot.is_finite() && pivot < upper)
                        .then(|| raised(&section, pivot, outer, cutter, limits, tilt_clearance))
                        .and_then(Result::ok)
                        .filter(|cuts| {
                            cuts.len() < upright.len()
                                && clear(cuts)
                                && cuts.iter().all(|c| {
                                    if c.slope == 0. {
                                        return true;
                                    }
                                    // At the interface, the generator may
                                    // already have a gap. Above it, that gap
                                    // shrinks at most by the excess inward
                                    // slope times the remaining height.
                                    let edge = c.slope.mul_add(upper - c.z, c.y);
                                    let loss = (-c.slope - upper_draft).max(0.) * (top - upper);
                                    edge.is_finite()
                                        && edge >= at(profile, upper) + limits.leave_min + loss
                                        && c.z
                                            + cutter.flute_length()
                                                / chipwise_trig::hypot(c.slope, 1.)
                                            >= top + margin
                                })
                        })
                }
                _ => None,
            };
            if let Some(cuts) = proposal {
                cuts
            } else if clear(&upright) {
                upright
            } else {
                return Err(Refusal::Shank);
            }
        };
        total += cuts.len();
        if total > MAX_CUTS {
            return Err(Refusal::Resolution);
        }
        layers.push(cuts);
        upper_draft = d;
        upper = z;
    }
    Ok(layers)
}

// The final upright stroke clears the full span up to this layer's top.
// Its inner edge bounds the material for the inclined bands that follow.
fn raised(
    section: &[(f64, f64)],
    pivot: f64,
    outer: f64,
    cutter: &Cutter,
    limits: Limits,
    clearance: f64,
) -> Result<Vec<Cut>, Refusal> {
    let mut cuts = Vec::new();
    let mut remaining = outer;
    let split = (pivot, at(section, pivot));
    if pivot > section[0].0 {
        let mut bottom = section
            .iter()
            .copied()
            .take_while(|p| p.0 < pivot)
            .collect::<Vec<_>>();
        bottom.push(split);
        cuts = schedule(&bottom, outer, cutter, limits, Mode::Levels)?;
        remaining = cuts.last().ok_or(Refusal::Resolution)?.y;
    }
    let mut band = vec![split];
    band.extend(section.iter().copied().filter(|p| p.0 > pivot));
    cuts.extend(schedule_above_floor(
        &band,
        remaining,
        cutter,
        limits,
        Mode::Bands,
        clearance,
    )?);
    Ok(cuts)
}

#[cfg(test)]
#[path = "layer_tests.rs"]
mod tests;
