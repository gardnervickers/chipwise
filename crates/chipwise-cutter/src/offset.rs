//! Analytic upper-envelope construction for meridian offsets.

use crate::{CutterError, Profile, ProfilePoint, ProfileSegment, SegmentRole};

impl Profile {
    /// Dilates the closed revolved solid by a ball of radius `allowance` in mm.
    ///
    /// At height `z`, the new radius is the maximum of
    /// `R(q) + sqrt(allowance² - (z - q)²)` over source heights `q` within
    /// the allowance. The envelope consists of outward parallel lines and
    /// circular arcs, trimmed at their intersections, and circles around
    /// corners. Horizontal faces translate axially.
    ///
    /// The result stays in the source frame. Its lowest height is
    /// `self.z_range().0 - allowance` (usually `-allowance`). Use
    /// [`Profile::translated`] to move the new tip to zero. The implicit top
    /// disc is included in the solid and grows an upper roundover.
    ///
    /// Offset surface pieces inherit the source role. Rounds between different
    /// roles and rounds at an implicit top disc are marked non-cutting.
    /// Negative or non-finite allowances return an error.
    pub fn offset(&self, allowance: f64) -> Result<Self, CutterError> {
        if !allowance.is_finite() || allowance < 0.0 {
            return Err(CutterError::InvalidAllowance { allowance });
        }
        if allowance == 0.0 {
            return Ok(self.clone());
        }

        let source = self.segments();
        let mut candidates = Vec::new();
        let mut faces = Vec::new();
        let mut incoming = None;
        let mut lower_join = None;
        for (index, &segment) in source.iter().enumerate() {
            let start = segment.start();
            let role = segment.role();
            if lower_join.is_none() {
                let round_role = incoming.map_or(role, |previous| common_role(previous, role));
                add_vertex_round(&mut candidates, start, allowance, round_role);
            }
            let upper_join = source
                .get(index + 1)
                .and_then(|&next| tangent_join(segment, next, allowance));
            add_parallel(
                &mut candidates,
                &mut faces,
                segment,
                allowance,
                [lower_join, upper_join],
            );
            lower_join = upper_join;
            incoming = Some(role);
        }
        let Some(last) = source.last() else {
            return Err(offset_error("The source profile has no boundary."));
        };
        let top = last.end();
        let top_role = if top.r > 0.0 {
            faces.push(HorizontalFace {
                z: top.z + allowance,
                inner: 0.0,
                outer: top.r,
                role: SegmentRole::NonCutting,
            });
            SegmentRole::NonCutting
        } else {
            last.role()
        };
        add_vertex_round(&mut candidates, top, allowance, top_role);
        build_envelope(&candidates, &faces)
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    start: ProfilePoint,
    end: ProfilePoint,
    curve: Curve,
    role: SegmentRole,
}

#[derive(Clone, Copy)]
enum Curve {
    Line,
    Circle {
        center: ProfilePoint,
        radius: f64,
        outer: bool,
    },
}

#[derive(Clone, Copy)]
struct HorizontalFace {
    z: f64,
    inner: f64,
    outer: f64,
    role: SegmentRole,
}

struct Normal {
    direction: ProfilePoint,
    roundoff: f64,
}

impl Candidate {
    fn radius_at(self, z: f64) -> f64 {
        if z == self.start.z {
            return self.start.r;
        }
        if z == self.end.z {
            return self.end.r;
        }
        match self.curve {
            Curve::Line => {
                let fraction = (z - self.start.z) / (self.end.z - self.start.z);
                fraction.mul_add(self.end.r - self.start.r, self.start.r)
            }
            Curve::Circle {
                center,
                radius,
                outer,
            } => {
                let axial = (z - center.z).abs();
                let radial = (radius - axial).max(0.0).sqrt() * (radius + axial).sqrt();
                center.r + if outer { radial } else { -radial }
            }
        }
    }

    fn segment(self, low: f64, high: f64) -> ProfileSegment {
        let start = ProfilePoint::new(self.radius_at(low), low);
        let end = ProfilePoint::new(self.radius_at(high), high);
        let role = self.role;
        match self.curve {
            Curve::Line => ProfileSegment::Line { start, end, role },
            Curve::Circle { center, outer, .. } => ProfileSegment::Arc {
                start,
                end,
                center,
                ccw: outer,
                role,
            },
        }
    }

    fn accepts_branch(self, point: ProfilePoint) -> bool {
        match self.curve {
            Curve::Line => true,
            Curve::Circle { center, outer, .. } => {
                let epsilon = roundoff(point.r, center.r);
                if outer {
                    point.r >= center.r - epsilon
                } else {
                    point.r <= center.r + epsilon
                }
            }
        }
    }
}

fn add_parallel(
    candidates: &mut Vec<Candidate>,
    faces: &mut Vec<HorizontalFace>,
    segment: ProfileSegment,
    allowance: f64,
    joins: [Option<ProfilePoint>; 2],
) {
    let start = segment.start();
    let end = segment.end();
    let role = segment.role();
    let curve = match segment {
        ProfileSegment::Line { .. } => {
            let dr = end.r - start.r;
            let dz = end.z - start.z;
            if dz == 0.0 {
                if dr != 0.0 {
                    faces.push(HorizontalFace {
                        z: start.z - allowance.copysign(dr),
                        inner: start.r.min(end.r),
                        outer: start.r.max(end.r),
                        role,
                    });
                }
                return;
            }
            Curve::Line
        }
        ProfileSegment::Arc { center, ccw, .. } => {
            let endpoint_radius = |p: ProfilePoint| (p.r - center.r).hypot(p.z - center.z);
            let radius = endpoint_radius(start).max(endpoint_radius(end));
            let signed_allowance = if ccw { allowance } else { -allowance };
            let offset_radius = radius + signed_allowance;
            if offset_radius <= 0.0 {
                // On an inner arc the stationary point stops being a maximum
                // when the ball reaches the arc radius. Vertices supply the
                // envelope from that allowance onward.
                return;
            }
            Curve::Circle {
                center,
                radius: offset_radius,
                outer: ccw,
            }
        }
    };
    let endpoint = |point, join: Option<ProfilePoint>| {
        join.unwrap_or_else(|| {
            offset_point(point, outward_normal(segment, point).direction, allowance)
        })
    };
    let start = endpoint(start, joins[0]);
    let end = endpoint(end, joins[1]);
    if start.z < end.z {
        candidates.push(Candidate {
            start,
            end,
            curve,
            role,
        });
    }
}

fn outward_normal(segment: ProfileSegment, point: ProfilePoint) -> Normal {
    let (from, to, dr, dz) = match segment {
        ProfileSegment::Line { start, end, .. } => (start, end, end.z - start.z, start.r - end.r),
        ProfileSegment::Arc { center, ccw, .. } => {
            let sign = if ccw { 1.0 } else { -1.0 };
            (
                center,
                point,
                sign * (point.r - center.r),
                sign * (point.z - center.z),
            )
        }
    };
    let length = dr.hypot(dz);
    let scale = from
        .r
        .abs()
        .max(from.z.abs())
        .max(to.r.abs())
        .max(to.z.abs());
    // Subtracting two rounded coordinates introduces absolute error at the
    // coordinates' scale. Normalization amplifies it by the inverse radius
    // or line length, which matters for small blends far from the origin.
    let roundoff = match segment {
        ProfileSegment::Line { .. } if dr == 0.0 || dz == 0.0 => 0.0,
        _ => 8.0 * f64::EPSILON * (1.0 + scale / length),
    };
    Normal {
        direction: ProfilePoint::new(dr / length, dz / length),
        roundoff,
    }
}

fn offset_point(point: ProfilePoint, normal: ProfilePoint, allowance: f64) -> ProfilePoint {
    ProfilePoint::new(
        point.r + allowance * normal.r,
        point.z + allowance * normal.z,
    )
}

fn tangent_join(
    incoming: ProfileSegment,
    outgoing: ProfileSegment,
    allowance: f64,
) -> Option<ProfilePoint> {
    let point = incoming.end();
    let before = outward_normal(incoming, point);
    let after = outward_normal(outgoing, point);
    let difference =
        (before.direction.r - after.direction.r).hypot(before.direction.z - after.direction.z);
    // Keep the endpoint adjustment under the offset's numerical error even
    // when the source is poorly conditioned on an absolute coordinate grid.
    if !difference.is_finite()
        || difference > before.roundoff + after.roundoff
        || allowance * difference > 1e-10
    {
        return None;
    }
    // A smooth vertex can maximize the radial envelope only on its normal.
    // Both adjacent curves already pass through that point. Evaluate it once:
    // independent projections can give it two heights and expose a spurious
    // sliver of the otherwise hidden vertex circle between them.
    let shared = if after.roundoff < before.roundoff {
        after.direction
    } else {
        before.direction
    };
    Some(offset_point(point, shared, allowance))
}

fn add_vertex_round(
    candidates: &mut Vec<Candidate>,
    center: ProfilePoint,
    radius: f64,
    role: SegmentRole,
) {
    candidates.push(Candidate {
        start: ProfilePoint::new(center.r, center.z - radius),
        end: ProfilePoint::new(center.r, center.z + radius),
        curve: Curve::Circle {
            center,
            radius,
            outer: true,
        },
        role,
    });
}

fn build_envelope(
    candidates: &[Candidate],
    faces: &[HorizontalFace],
) -> Result<Profile, CutterError> {
    let mut heights = Vec::with_capacity(2 * candidates.len());
    for (index, candidate) in candidates.iter().copied().enumerate() {
        if ![
            candidate.start.z,
            candidate.start.r,
            candidate.end.z,
            candidate.end.r,
        ]
        .into_iter()
        .all(f64::is_finite)
            || candidate.start.z >= candidate.end.z
        {
            return Err(offset_error(
                "The allowance exceeds the resolution of the profile coordinates.",
            ));
        }
        heights.extend([candidate.start.z, candidate.end.z]);
        for other in candidates[index + 1..].iter().copied() {
            add_crossings(candidate, other, &mut heights);
        }
    }
    heights.sort_by(f64::total_cmp);
    heights.dedup_by(|a, b| *a == *b);

    // Between consecutive endpoints or intersections the active curves have
    // a fixed radial ordering, so one midpoint selects the entire band.
    let mut runs: Vec<(usize, f64, f64)> = Vec::new();
    for window in heights.windows(2) {
        let low = window[0];
        let high = window[1];
        let mid = low.midpoint(high);
        let mut best: Option<(usize, f64)> = None;
        for (index, candidate) in candidates.iter().copied().enumerate() {
            if low < candidate.start.z || high > candidate.end.z {
                continue;
            }
            let radius = candidate.radius_at(mid);
            if !radius.is_finite() {
                return Err(offset_error(
                    "The offset radius is outside the representable range.",
                ));
            }
            if best.is_none_or(|(previous, best_radius)| {
                radius > best_radius
                    || (radius == best_radius
                        && candidate.role == SegmentRole::NonCutting
                        && candidates[previous].role == SegmentRole::Cutting)
            }) {
                best = Some((index, radius));
            }
        }
        let Some((winner, _)) = best else {
            return Err(offset_error(
                "The parallel surfaces do not span the offset height.",
            ));
        };
        if let Some((previous, _, end)) = runs.last_mut()
            && *previous == winner
        {
            *end = high;
        } else {
            runs.push((winner, low, high));
        }
    }

    let Some(&(_, low, _)) = runs.first() else {
        return Err(offset_error("The offset has no axial extent."));
    };
    let mut segments = Vec::new();
    let mut end = ProfilePoint::new(0.0, low);
    for (index, low, high) in runs {
        let segment = candidates[index].segment(low, high);
        bridge(&mut segments, end, segment.start(), faces, segment.role());
        end = segment.end();
        segments.push(segment);
    }
    // The closure at the upper face is implicit in Profile. Keeping its role
    // explicit here marks it and its roundover as non-cutting surfaces.
    bridge(
        &mut segments,
        end,
        ProfilePoint::new(0.0, end.z),
        faces,
        SegmentRole::NonCutting,
    );
    Profile::new(segments)
}

fn bridge(
    segments: &mut Vec<ProfileSegment>,
    start: ProfilePoint,
    end: ProfilePoint,
    faces: &[HorizontalFace],
    fallback: SegmentRole,
) {
    // Suppress tiny numerical seams, within the profile's join tolerance.
    if (start.r - end.r).abs() <= roundoff(start.r, end.r).min(1e-9) {
        return;
    }
    let low = start.r.min(end.r);
    let high = start.r.max(end.r);
    let visible_faces: Vec<_> = faces
        .iter()
        .filter(|face| face.z == start.z && face.inner < high && face.outer > low)
        .collect();
    let mut stations = vec![low, high];
    for face in &visible_faces {
        stations.extend([face.inner.clamp(low, high), face.outer.clamp(low, high)]);
    }
    stations.sort_by(f64::total_cmp);
    stations.dedup_by(|a, b| *a == *b);
    if end.r < start.r {
        stations.reverse();
    }
    for pair in stations.windows(2) {
        let mid = pair[0].midpoint(pair[1]);
        let role = visible_faces
            .iter()
            .filter(|face| (face.inner..=face.outer).contains(&mid))
            .map(|face| face.role)
            .reduce(common_role)
            .unwrap_or(fallback);
        segments.push(ProfileSegment::Line {
            start: ProfilePoint::new(pair[0], start.z),
            end: ProfilePoint::new(pair[1], start.z),
            role,
        });
    }
}

fn common_role(first: SegmentRole, second: SegmentRole) -> SegmentRole {
    if first == second {
        first
    } else {
        SegmentRole::NonCutting
    }
}

fn roundoff(a: f64, b: f64) -> f64 {
    32.0 * f64::EPSILON * a.abs().max(b.abs()).max(1.0)
}

fn offset_error(message: &str) -> CutterError {
    CutterError::OffsetGeometry {
        message: message.to_owned(),
    }
}

fn add_crossings(first: Candidate, second: Candidate, heights: &mut Vec<f64>) {
    let low = first.start.z.max(second.start.z);
    let high = first.end.z.min(second.end.z);
    if low >= high {
        return;
    }
    let mut add = |point: ProfilePoint| {
        if point.z > low + roundoff(point.z, low)
            && point.z < high - roundoff(point.z, high)
            && first.accepts_branch(point)
            && second.accepts_branch(point)
        {
            heights.push(point.z);
        }
    };
    match (first.curve, second.curve) {
        (Curve::Line, Curve::Line) => {
            let delta_r = second.start.r - first.start.r;
            let delta_z = second.start.z - first.start.z;
            let (dr1, dz1) = line_direction(first);
            let (dr2, dz2) = line_direction(second);
            let determinant = dr1 * dz2 - dz1 * dr2;
            if determinant != 0.0 {
                let distance = (delta_r * dz2 - delta_z * dr2) / determinant;
                add(ProfilePoint::new(
                    distance.mul_add(dr1, first.start.r),
                    distance.mul_add(dz1, first.start.z),
                ));
            }
        }
        (Curve::Line, Curve::Circle { center, radius, .. }) => {
            line_circle(first, center, radius, add);
        }
        (Curve::Circle { center, radius, .. }, Curve::Line) => {
            line_circle(second, center, radius, add);
        }
        (
            Curve::Circle {
                center: first_center,
                radius: first_radius,
                ..
            },
            Curve::Circle {
                center: second_center,
                radius: second_radius,
                ..
            },
        ) => circle_circle(
            first_center,
            first_radius,
            second_center,
            second_radius,
            add,
        ),
    }
}

fn line_direction(line: Candidate) -> (f64, f64) {
    let dr = line.end.r - line.start.r;
    let dz = line.end.z - line.start.z;
    let length = dr.hypot(dz);
    (dr / length, dz / length)
}

fn line_circle(
    line: Candidate,
    center: ProfilePoint,
    radius: f64,
    mut add: impl FnMut(ProfilePoint),
) {
    let (dr, dz) = line_direction(line);
    let delta_r = center.r - line.start.r;
    let delta_z = center.z - line.start.z;
    let along = delta_r * dr + delta_z * dz;
    let perpendicular = (delta_r * dz - delta_z * dr).abs();
    let near = radius - perpendicular;
    let epsilon = roundoff(radius, perpendicular);
    if near < -epsilon {
        return;
    }
    let half_chord = if near <= epsilon {
        0.0
    } else {
        near.sqrt() * (radius + perpendicular).sqrt()
    };
    for distance in [along - half_chord, along + half_chord] {
        add(ProfilePoint::new(
            distance.mul_add(dr, line.start.r),
            distance.mul_add(dz, line.start.z),
        ));
    }
}

fn circle_circle(
    first: ProfilePoint,
    first_radius: f64,
    second: ProfilePoint,
    second_radius: f64,
    mut add: impl FnMut(ProfilePoint),
) {
    let dr = second.r - first.r;
    let dz = second.z - first.z;
    let distance = dr.hypot(dz);
    let sum = first_radius + second_radius;
    let difference = (first_radius - second_radius).abs();
    let outer_gap = sum - distance;
    let inner_gap = distance - difference;
    let epsilon = roundoff(sum, distance);
    if distance == 0.0 || outer_gap < -epsilon || inner_gap < -epsilon {
        return;
    }
    let direction_r = dr / distance;
    let direction_z = dz / distance;
    let along = (distance + (first_radius - second_radius) / distance * sum) / 2.0;
    let base_r = along.mul_add(direction_r, first.r);
    let base_z = along.mul_add(direction_z, first.z);
    let half_chord = if outer_gap <= epsilon || inner_gap <= epsilon {
        0.0
    } else {
        // Heron's formula, factored to avoid subtracting nearly equal squares.
        outer_gap.sqrt()
            * (sum + distance).sqrt()
            * (inner_gap / distance).sqrt()
            * ((distance + difference) / distance).sqrt()
            / 2.0
    };
    for across in [-half_chord, half_chord] {
        add(ProfilePoint::new(
            across.mul_add(-direction_z, base_r),
            across.mul_add(direction_r, base_z),
        ));
    }
}
