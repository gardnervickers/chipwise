//! Candidate dimensions for open wall layers.
use super::{Refusal, count};

/// One pair of geometric limits to try in [super::schedule_layers].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerChoice {
    /// Horizontal step ceiling for [super::Limits], in mm.
    pub width: f64,
    /// Vertical step ceiling for [super::Layering], in mm.
    pub stepdown: f64,
    /// Number of operations to provision for the supplied wall height.
    pub layers: usize,
}

/// Offer up to four distinct width and depth pairs for a flat end mill.
/// Supply wall height (top minus floor in the section), cutting diameter,
/// and the two positive step ceilings in mm. Width may span at most the
/// diameter. The optional positive side contact target is in mm².
///
/// The original comes first. Then try limiting axial depth at full width,
/// an interior depth with the same layer count, and limiting width at the
/// original equal layer depth. A width change preserves the original
/// stepdown ceiling so unequal divisions can still be considered.
/// Without a contact target only the original
/// and interior depth are considered. An unrepresentable alternative is
/// omitted. Invalid limits or an unsupported original layer count fail.
///
/// The estimate assumes straight entry into a uniform radial slice with
/// cylindrical contact over the nominal layer height. It is only a search
/// hint. It ignores interfaces, inclination, prior stock, end contact and
/// links. Check every offered plan against the actual tool, incoming stock,
/// engagement limits and machine. In particular, the original may exceed
/// the target. These choices neither qualify nor rank motion.
pub fn layer_choices(
    height: f64,
    diameter: f64,
    width: f64,
    stepdown: f64,
    side_mm2: Option<f64>,
) -> Result<Vec<LayerChoice>, Refusal> {
    if ![height, diameter, width, stepdown]
        .into_iter()
        .chain(side_mm2)
        .all(|x| x.is_finite() && x > 0.)
        || width > diameter
    {
        return Err(Refusal::Limits);
    }
    let layers = count(height, stepdown)?;
    let original = LayerChoice {
        width,
        stepdown,
        layers,
    };
    let mut choices = vec![original];
    let radius = diameter / 2.;
    if radius == 0. {
        return Err(Refusal::Resolution);
    }
    let angle = chipwise_trig::acos(1. - width / radius);
    let angle = if angle == 0. {
        2. * chipwise_trig::asin((width / diameter).sqrt())
    } else {
        angle
    };
    if let Some(area) = side_mm2 {
        let depth = area / (radius * angle);
        if depth > 0.
            && depth < stepdown
            && let Ok(n) = count(height, depth)
        {
            choices.push(LayerChoice {
                width,
                stepdown: depth,
                layers: n,
            });
        }
    }

    // A step reaching H/(n-1) would drop a layer. Check again after
    // rounding, particularly when the endpoints are adjacent floats.
    let previous = *choices.last().unwrap();
    if previous.layers > 1 {
        let n = previous.layers as f64;
        let low = height / n;
        let high = stepdown.min(height / (n - 1.));
        let mid = low.midpoint(high);
        if low < mid
            && mid < high
            && mid != previous.stepdown
            && count(height, mid) == Ok(previous.layers)
        {
            choices.push(LayerChoice {
                stepdown: mid,
                ..previous
            });
        }
    }

    if let Some(area) = side_mm2 {
        let arc = area / (height / layers as f64 * radius);
        if arc > 0. && arc < angle {
            // Equivalent to R (1 - cos(arc)), stable at small angles.
            let candidate = diameter * chipwise_trig::sin(0.5 * arc).powi(2);
            if candidate > 0. && candidate < width {
                choices.push(LayerChoice {
                    width: candidate,
                    ..original
                });
            }
        }
    }
    Ok(choices)
}
