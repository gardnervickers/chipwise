//! This is not a tolerance test. Prove inclusion of every cutter pose in
//! a previous cut, or a true axial withdrawal from its swept volume with
//! an independently clear top. No credit from a nearby axis or a chord
//! of uncertain motion, even if the discrepancy is below a numeric pad.

use super::*;
use robust::{Coord, orient2d};

impl Stroke {
    /// Does this exact straight movement follow the positive tool axis?
    /// If reversed, test the opposite direction. This only selects a
    /// policy for a commanded return and proves no stock clearance.
    pub fn axial_withdrawal(&self, reversed: bool) -> bool {
        if !exact(self) || self.chord().is_err() {
            return false;
        }
        if reversed {
            axial(self.end, self.from.tip, self.from.axis)
        } else {
            axial(self.from.tip, self.end, self.from.axis)
        }
    }
}

impl Prefix {
    /// Is the complete nominal cutting path contained in matching earlier
    /// cutting strokes within the supplied displacement tolerance? This
    /// only addresses whether repeating a cut can reach new material
    /// beyond that tolerance. It establishes neither empty space nor a gap.
    pub fn previous_cut(
        &self,
        stroke: &Stroke,
        tolerance_mm: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.ready(budget)?;
        budget.charge(1)?;
        let chord = stroke.chord()?;
        if !stroke.cutting || !tolerance_mm.is_finite() || tolerance_mm < 0. {
            return Err(Stop::Invalid);
        }
        if !representable(stroke) {
            return Ok(false);
        }
        let within = |prior: &Stroke| {
            if exact(stroke) && exact(prior) {
                return true;
            }
            prior.chord().is_ok_and(|p| {
                (p.uncertainty(&prior.profile) + chord.uncertainty(&stroke.profile)).next_up()
                    <= tolerance_mm
            })
        };
        let matched = self.matched_path(stroke, within, budget)? == Some(stroke.end);
        budget.charge(0)?;
        Ok(matched)
    }

    fn matched_path(
        &self,
        s: &Stroke,
        within: impl Fn(&Stroke) -> bool,
        budget: &mut Budget<'_>,
    ) -> Result<Option<Point>, Stop> {
        let mut cursor = s.from.tip;
        let direction = sub(s.end, s.from.tip);
        let k = (0..3)
            .max_by(|&i, &j| direction[i].abs().total_cmp(&direction[j].abs()))
            .unwrap();
        let ahead = |a: Point, b: Point| {
            if direction[k] > 0. {
                a[k] > b[k]
            } else {
                a[k] < b[k]
            }
        };
        // Traverse the connected union of exactly matching earlier cuts.
        // A peck may span several such strokes. An unmatched interval,
        // however short, cannot be skipped.
        loop {
            let mut best = cursor;
            let mut match_pose = false;
            self.search(Bounds::point(cursor), budget, true, &mut |prior, budget| {
                if !prior.cutting
                    || !representable(prior)
                    || !within(prior)
                    || prior.from.axis != s.from.axis
                    || prior.profile.digest != s.profile.digest
                {
                    return Ok(false);
                }
                budget.charge(s.profile.bands.len())?;
                if prior.profile.bands != s.profile.bands
                    || !between(cursor, prior.from.tip, prior.end)
                {
                    return Ok(false);
                }
                match_pose = true;
                if between(s.end, prior.from.tip, prior.end) {
                    best = s.end;
                    return Ok(true);
                }
                for end in [prior.from.tip, prior.end] {
                    if ahead(end, best) && between(end, cursor, s.end) {
                        best = end;
                    }
                }
                Ok(false)
            })?;
            if match_pose && best == s.end {
                return Ok(Some(best));
            }
            if best == cursor {
                return Ok(match_pose.then_some(cursor));
            }
            cursor = best;
        }
    }

    pub(super) fn retraced(
        &self,
        s: &Stroke,
        chord: Chord,
        gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        if !exact(s) || s.from.tip == s.end {
            return Ok(false);
        }
        // A reverse axial return has the same swept cutter volume as
        // withdrawal. Start path inclusion at the lower station in either
        // direction. The independent top and body checks see the actual
        // incoming state and the full original interval.
        let reversed;
        let path = if axial(s.end, s.from.tip, s.from.axis) {
            reversed = Stroke {
                from: Pose {
                    tip: s.end,
                    ..s.from
                },
                end: s.from.tip,
                ..s.clone()
            };
            &reversed
        } else {
            s
        };
        let Some(cursor) = self.matched_path(path, exact, budget)? else {
            return Ok(false);
        };
        if cursor == path.end {
            return Ok(true);
        }
        // A widening tool at any point of this upward stroke is a subset
        // of the earlier endpoint volume below its original top. Above it
        // the swept top disc bounds every cutter point. It still needs a
        // strict gap. The shank and holder are checked separately.
        if !axial(cursor, path.end, path.from.axis) {
            return Ok(false);
        }
        self.top_clear(s, chord, gap, budget)
    }

    /// A fixed-axis rise and the short high join to its stored endpoint.
    /// The producer supplies the actual command, never inferred from a
    /// near-parallel chord. Return the full enclosing chord deviation for
    /// history along with the verdict.
    pub fn joined_lift(
        &self,
        s: &Stroke,
        rise: f64,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<(Clearance, f64), Stop> {
        self.ready(budget)?;
        let deviation = (s.chord()?.pad * 4.).next_up();
        if !exact(s) || s.cutting || !rise.is_finite() || rise <= 0. {
            return Err(Stop::Invalid);
        }
        let n = chipwise_geom::array::normalize(s.from.axis).ok_or(Stop::Invalid)?;
        let delta = sub(s.end, s.from.tip);
        if norm(sub(delta, chipwise_geom::array::scale(n, rise))) > s.chord()?.pad
            || dot(delta, n) <= 0.
        {
            return Err(Stop::Invalid);
        }
        let strict = Policy {
            allow_retrace: false,
            ..policy
        };
        // At every common parameter the nominal line and axis law
        // differ by at most their high-end displacement. The entire
        // terminal join is also in that ball. Never extend retrace into
        // the join or assume a near endpoint is clear.
        let mut enclosure = s.clone();
        enclosure.error = deviation;
        if policy.cutter_gap == 0.
            && policy.allow_retrace
            && self.commanded_lift(s, rise, policy, budget)?
        {
            enclosure.from.tip = s.end;
            let join = self.check(&enclosure, strict, budget)?;
            return Ok((
                if join == Clearance::Clear {
                    Clearance::Retrace
                } else {
                    join
                },
                deviation,
            ));
        }
        Ok((self.check(&enclosure, strict, budget)?, deviation))
    }

    /// A decoded controller command whose law is an exact positive rise
    /// along the fixed tool direction, independently of how its endpoints
    /// round in part coordinates. The producer MUST establish that law from
    /// unchanged transverse and rotary joints and the rigid kinematic model,
    /// with unchanged placement, tool, gauge and compensation. Never infer
    /// it from proximity of two part coordinates. Supply the subtraction
    /// of the two axial machine coordinates as `rise_mm`. Only for explicitly
    /// authorized zero-gap fed withdrawals from an exact cutting pose.
    pub fn commanded_lift(
        &self,
        s: &Stroke,
        rise_mm: f64,
        policy: Policy,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        self.ready(budget)?;
        budget.charge(s.profile.bands.len() + 1)?;
        let mut chord = s.chord()?;
        if ![policy.cutter_gap, policy.body_gap]
            .into_iter()
            .all(|x| (0.0..=1e12).contains(&x))
            || !rise_mm.is_finite()
        {
            return Err(Stop::Invalid);
        }
        if s.cutting || policy.cutter_gap != 0. || !exact(s) || rise_mm <= 0. || s.end == s.from.tip
        {
            return Ok(false);
        }
        // At fixed orientation the difference between two lines sharing
        // a start is maximal at their ends. Bound the last-bit error in
        // normalization, machine subtraction and part-frame evaluation.
        let n = chipwise_geom::array::normalize(s.from.axis).ok_or(Stop::Invalid)?;
        let delta = sub(s.end, s.from.tip);
        let residual = norm(sub(delta, chipwise_geom::array::scale(n, rise_mm)));
        if residual > chord.pad || dot(n, delta) <= 0. {
            return Ok(false);
        }
        // The extra pad is only used to expand the obstacle query for
        // the top and body. It can never grant a motion equivalence.
        chord.pad = (chord.pad * 4.).next_up();
        let pose = Stroke {
            end: s.from.tip,
            ..s.clone()
        };
        if self.matched_path(&pose, exact, budget)?.is_none()
            || !self.top_clear(s, chord, 0., budget)?
        {
            return Ok(false);
        }
        self.body_clear(s, chord, policy.body_gap, budget)
    }

    fn top_clear(
        &self,
        s: &Stroke,
        chord: Chord,
        gap: f64,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        let mut top: Option<Band> = None;
        for &b in s
            .profile
            .bands
            .iter()
            .filter(|b| b.component == Component::Cutter)
        {
            if !b.widens() || top.is_some_and(|p| p.high != b.low || p.radius > b.bottom()) {
                return Ok(false);
            }
            top = Some(b);
        }
        let Some(band) = top.map(Band::top_disc) else {
            return Ok(false);
        };
        // Use the original (larger) interval for this conservative test.
        let Some(region) = chord.bounds(band, gap).intersection(self.bounds()) else {
            return Ok(true);
        };
        let travel = Travel {
            stock: self,
            stroke: s,
            chord,
            band,
            gap,
        };
        Ok(travel.cover(region, 0, budget)? == Clearance::Clear)
    }
}

pub(super) fn exact(s: &Stroke) -> bool {
    s.error == 0. && s.profile.error == 0. && representable(s)
}

fn representable(s: &Stroke) -> bool {
    s.profile.angle == 0.
        && s.from
            .tip
            .into_iter()
            .chain(s.end)
            .chain(s.from.axis)
            .all(|x| x == 0. || x.abs() >= 1e-100)
}

fn collinear(a: Point, b: Point, p: Point) -> bool {
    (0..3).all(|i| {
        let project = |q: Point| Coord {
            x: q[i],
            y: q[(i + 1) % 3],
        };
        orient2d(project(a), project(b), project(p)) == 0.
    })
}

pub(super) fn between(p: Point, a: Point, b: Point) -> bool {
    p == a
        || p == b
        || (0..3).all(|i| a[i].min(b[i]) <= p[i] && p[i] <= a[i].max(b[i])) && collinear(a, b, p)
}

pub(super) fn axial(a: Point, b: Point, axis: Point) -> bool {
    let d = sub(b, a);
    if let Some(i) = (0..3).find(|&i| axis[i] != 0. && (0..3).all(|j| j == i || axis[j] == 0.)) {
        return d[i] * axis[i] > 0. && (0..3).all(|j| j == i || a[j] == b[j]);
    }
    // Error-free subtraction tail. A rounded direction is insufficient
    // for a zero-gap claim, even when exactly parallel after rounding.
    for i in 0..3 {
        let v = b[i] - d[i];
        let head = d[i] + v;
        if (b[i] - head) + (v - a[i]) != 0. {
            return false;
        }
    }
    dot(d, axis) > 0. && collinear([0.; 3], d, axis)
}

/// Compare dot(a,n) and dot(b,n) exactly. A coordinate normal is
/// common and cheap. For an oblique fixture the six products have at
/// most twelve nonoverlapping parts. The bounds checked in exact() and
/// Stroke::chord keep products and their residuals clear of underflow.
pub(super) fn height_cmp(a: Point, b: Point, n: Point) -> std::cmp::Ordering {
    if let Some(i) = (0..3).find(|&i| (0..3).all(|j| i == j || n[j] == 0.)) {
        let order = a[i].partial_cmp(&b[i]).unwrap();
        return if n[i] > 0. { order } else { order.reverse() };
    }
    let mut expansion = [0.; 12];
    let mut len = 0;
    for i in 0..3 {
        for x in [a[i], -b[i]] {
            let rounded = x * n[i];
            for mut carry in [x.mul_add(n[i], -rounded), rounded] {
                // Error-free TwoSum, least significant component first.
                for part in &mut expansion[..len] {
                    let sum = *part + carry;
                    let rounded_part = sum - carry;
                    *part = (*part - rounded_part) + (carry - (sum - rounded_part));
                    carry = sum;
                }
                expansion[len] = carry;
                len += 1;
            }
        }
    }
    expansion
        .into_iter()
        .rev()
        .find(|&x| x != 0.)
        .unwrap_or(0.)
        .partial_cmp(&0.)
        .unwrap()
}
