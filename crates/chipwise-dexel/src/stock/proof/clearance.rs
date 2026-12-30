//! Approval concerns a whole assembly against one incoming state. No
//! candidate clearance can depend on removal by that same movement.

use super::bands::{Band, Chord};
use super::*;

mod landing;
mod retrace;
mod strict;
mod withdrawal;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    /// Strict separation required on free travel.
    pub cutter_gap: f64,
    /// Strict separation required even on a return or landing.
    pub body_gap: f64,
    /// Explicitly accept a second result, [Clearance::Retrace], where an
    /// exact return introduces no new cutter interior but the cutter gap
    /// can be zero. A strict gap request must set this to false. This
    /// flag does not authorize a [Prefix::landing].
    pub allow_retrace: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clearance {
    /// The entire requested positive clearance has been established.
    Clear,
    /// Cutter only. No fresh interior intersection, possibly zero gap.
    Retrace,
    /// A strict point in the component and the incoming stock. Not merely
    /// contact with the requested clearance shell.
    Contact { component: Component, point: Point },
    Unknown {
        component: Component,
        reason: Reason,
    },
}

struct Travel<'a> {
    stock: &'a Prefix,
    stroke: &'a Stroke,
    chord: Chord,
    band: Band,
    gap: f64,
}

impl Prefix {
    pub fn check(
        &self,
        stroke: &Stroke,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<Clearance, Stop> {
        self.ready(budget)?;
        budget.charge(1)?;
        if ![policy.cutter_gap, policy.body_gap]
            .into_iter()
            .all(|x| (0.0..=1e12).contains(&x))
        {
            return Err(Stop::Invalid);
        }
        let chord = stroke.chord()?;
        let mut result = Clearance::Clear;
        let mut retraced = None;
        for &band in stroke.profile.bands.iter() {
            budget.charge(1)?;
            let cutter = band.component == Component::Cutter;
            if cutter && stroke.cutting {
                continue;
            }
            let gap = if cutter {
                policy.cutter_gap
            } else {
                policy.body_gap
            };
            let Some(b) = chord.bounds(band, gap).intersection(self.bounds()) else {
                continue;
            };
            if cutter && policy.allow_retrace {
                let covered = if let Some(v) = retraced {
                    v
                } else {
                    let v = self.retraced(stroke, chord, gap, budget)?;
                    retraced = Some(v);
                    v
                };
                if covered {
                    if result == Clearance::Clear {
                        result = Clearance::Retrace;
                    }
                    continue;
                }
            }
            let travel = Travel {
                stock: self,
                stroke,
                chord,
                band,
                gap,
            };
            match travel.cover(b, 0, budget)? {
                Clearance::Clear => {}
                contact @ Clearance::Contact { .. } => {
                    result = contact;
                    break;
                }
                other => result = other,
            }
        }
        budget.charge(0)?;
        Ok(result)
    }
    fn body_clear(
        &self,
        stroke: &Stroke,
        chord: Chord,
        gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        for &b in stroke
            .profile
            .bands
            .iter()
            .filter(|b| b.component != Component::Cutter)
        {
            if let Some(region) = chord.bounds(b, gap).intersection(self.bounds()) {
                let body = Travel {
                    stock: self,
                    stroke,
                    chord,
                    band: b,
                    gap,
                };
                if body.cover(region, 0, budget)? != Clearance::Clear {
                    return Ok(false);
                }
            }
        }
        budget.charge(0)?;
        Ok(true)
    }
}

// The top levels also serve as a search for strict contact witnesses.
// That search can improve a refusal but can never establish clearance.
const WITNESS_LEVELS: u8 = 5;

impl Travel<'_> {
    /// A shank on an active cut may follow material already removed by
    /// the cutter within this stroke. In that case this whole-chord test
    /// cannot establish contact. A producer can subdivide time and retry.
    fn witness(&self, p: Point, solid: bool, budget: &mut Budget<'_>) -> Result<bool, Stop> {
        if !self.chord.inside(self.band, p) {
            return Ok(false);
        }
        let point = Bounds::point(p);
        if self.stroke.cutting {
            for &b in self.stroke.profile.bands.iter() {
                budget.charge(1)?;
                if b.component == Component::Cutter && !self.chord.excludes(b, point, 0.) {
                    return Ok(false);
                }
            }
        }
        Ok(solid || self.stock.classify(point, budget)? == Class::Solid)
    }

    /// Closed child boxes meet at an identical stored coordinate. Both
    /// must be excluded. Missing a tiny feature at all candidate witnesses
    /// can only leave the parent unresolved.
    fn cover(&self, region: Bounds, depth: u8, budget: &mut Budget<'_>) -> Result<Clearance, Stop> {
        budget.charge(1)?;
        if self.chord.excludes(self.band, region, self.gap) {
            return Ok(Clearance::Clear);
        }
        if depth == 0 {
            budget.charge(1)?;
            if self
                .chord
                .above_seed(self.band, self.gap, self.stock.seed.as_ref())
            {
                return Ok(Clearance::Clear);
            }
        }
        let component = self.band.component;
        // An orbiting shank can nearly fill an earlier bore. Try the
        // strict whole-band proof before repeating a deep stock search
        // for each individual potential contact on its rim.
        if depth == 0 && component == Component::Shank && self.strict_columns(region, budget)? {
            return Ok(Clearance::Clear);
        }
        let class = self.stock.classify(region, budget)?;
        if class == Class::Air {
            return Ok(Clearance::Clear);
        }
        let middle = region.center();
        // The clearance shell can be much larger than the actual band.
        // Probe the candidate interior before following a shell boundary.
        if depth == 0
            && self.gap > 0.
            && let Some(core) = self.chord.bounds(self.band, 0.).intersection(region)
            && self.witness(core.center(), class == Class::Solid, budget)?
        {
            return Ok(Clearance::Contact {
                component,
                point: core.center(),
            });
        }
        if self.witness(middle, class == Class::Solid, budget)? {
            return Ok(Clearance::Contact {
                component,
                point: middle,
            });
        }
        if depth == 0 && self.band.low < self.band.high {
            for point in self.chord.rim(self.band, middle) {
                budget.charge(1)?;
                if region.intersects(Bounds::point(point))
                    && self.witness(point, class == Class::Solid, budget)?
                {
                    return Ok(Clearance::Contact { component, point });
                }
            }
        }
        if depth == 0 && matches!(class, Class::Unknown(_)) && self.unresolved_cap(budget)? {
            if let Some(point) = self.contact_in(region, depth, budget)? {
                return Ok(Clearance::Contact { component, point });
            }
            return Ok(Clearance::Unknown {
                component,
                reason: Reason::Boundary,
            });
        }
        if depth == 0
            && matches!(class, Class::Unknown(_))
            && component != Component::Shank
            && (self.strict_columns(region, budget)? || self.mixed_cover(region, budget)?)
        {
            return Ok(Clearance::Clear);
        }
        let Some((left, right)) = bisect(region).filter(|_| depth < 48) else {
            let reason = match class {
                Class::Unknown(reason) => reason,
                _ => Reason::Precision,
            };
            return Ok(Clearance::Unknown { component, reason });
        };
        // Test sibling centers before descending along a tangent edge.
        if depth < WITNESS_LEVELS {
            for child in [left, right] {
                let point = child.center();
                if self.witness(point, class == Class::Solid, budget)? {
                    return Ok(Clearance::Contact { component, point });
                }
            }
        }
        let first = self.cover(left, depth + 1, budget)?;
        if first == Clearance::Clear {
            self.cover(right, depth + 1, budget)
        } else if depth < WITNESS_LEVELS && matches!(first, Clearance::Unknown { .. }) {
            // Clearance already failed on the first child. A positive
            // sibling can no longer help. Keep the same broad witness
            // search without launching another complete depth-48 proof
            // from each sibling of an unresolved tangent.
            if let Some(point) = self.contact_in(right, depth + 1, budget)? {
                return Ok(Clearance::Contact { component, point });
            }
            Ok(first)
        } else {
            Ok(first)
        }
    }

    /// Its center has already been tested by the parent. Failure here
    /// retains the original unresolved result, even on a completely
    /// empty set of sample points.
    fn contact_in(
        &self,
        region: Bounds,
        depth: u8,
        budget: &mut Budget<'_>,
    ) -> Result<Option<Point>, Stop> {
        if depth >= WITNESS_LEVELS {
            return Ok(None);
        }
        budget.charge(1)?;
        if self.chord.excludes(self.band, region, 0.) {
            return Ok(None);
        }
        let Some((left, right)) = bisect(region) else {
            return Ok(None);
        };
        for child in [left, right] {
            let p = child.center();
            if self.witness(p, false, budget)? {
                return Ok(Some(p));
            }
        }
        if let Some(p) = self.contact_in(left, depth + 1, budget)? {
            return Ok(Some(p));
        }
        self.contact_in(right, depth + 1, budget)
    }
}

fn bisect(region: Bounds) -> Option<(Bounds, Bounds)> {
    let width = sub(region.max, region.min);
    let axis = (0..3)
        .max_by(|&i, &j| width[i].total_cmp(&width[j]))
        .unwrap();
    let mid = region.min[axis].midpoint(region.max[axis]);
    if mid <= region.min[axis] || mid >= region.max[axis] {
        return None;
    }
    let mut left = region;
    let mut right = region;
    left.max[axis] = mid;
    right.min[axis] = mid;
    Some((left, right))
}
