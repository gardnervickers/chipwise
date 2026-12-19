//! Convert part-frame boundaries and mesh shadows into chart regions.

use chipwise_geom::{
    Aabb2, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, PointIn, Polyline3, SurfaceHint,
    TriMesh, Unit3, Vec2,
    plane2d::{Contour2, Plane2dError, Region2, Seg2},
    region::silhouette,
};

use crate::chart::{ChartGeometry, StandardChart};

pub(super) fn edge_loop(
    chart: &dyn ChartGeometry,
    path: &Polyline3,
    tolerance: f64,
) -> Result<(Region2, f64), Plane2dError> {
    let standard = projection_geometry(chart)?;
    let points = path.points();
    if points[0].distance(points[points.len() - 1]) > tolerance {
        return Err(Plane2dError::Topology(
            "repeat the start of the part edge loop",
        ));
    }
    let first = chart.to_chart(points[0])?;
    let mut projected = vec![first];
    let mut correction = 0.0_f64;
    for pair in points.windows(2) {
        let from = projected[projected.len() - 1];
        let to = chart.unwrap_near(chart.to_chart(pair[1])?, from);
        correction = correction.max(sample_edge(
            chart,
            standard,
            [pair[0], pair[1]],
            [from, to],
            tolerance,
            &mut projected,
        )?);
    }
    let last = projected[projected.len() - 1];
    if first.distance(last) > tolerance {
        return Err(Plane2dError::Topology(
            "the part edge loop winds around the chart and encloses no bounded area",
        ));
    }
    projected.pop();
    Ok((
        Region2::from_contours(vec![polygon(projected)?], tolerance)?,
        correction,
    ))
}

pub(super) fn polygon(points: Vec<Point2>) -> Result<Contour2, Plane2dError> {
    let mut points = points;
    points.dedup();
    if points.first() == points.last() {
        points.pop();
    }
    Contour2::new(
        points
            .iter()
            .copied()
            .zip(points.iter().copied().cycle().skip(1))
            .map(|(from, to)| Seg2::Line { from, to })
            .collect(),
        true,
        0.0,
    )
}

pub(super) struct Shadow {
    pub(super) region: Region2,
    /// Fundamental window to crop after offsetting the extra coverage.
    pub(super) window: Option<Aabb2>,
    pub(super) correction_mm: f64,
}

/// A soup of part-frame triangles is projected and reunited by the mesh
/// silhouette kernel. Each periodic facet is replicated as needed so an
/// offset can continue through the seam before it is clipped to one turn.
pub(super) fn shadow(
    chart: &dyn ChartGeometry,
    triangles: impl IntoIterator<Item = [Point3; 3]>,
    pad: f64,
    tolerance: f64,
) -> Result<Shadow, Plane2dError> {
    let standard = projection_geometry(chart)?;
    let periodic = chart.period().map_or(0.0, |period| period.y);
    let mut projected = Vec::new();
    let mut bounds = Aabb2::empty();
    let mut angles = Vec::new();
    let mut correction = 0.0_f64;
    for triangle in triangles {
        let [a, b, c] = triangle;
        let a_chart = chart.to_chart(a)?;
        let coordinates = [
            a_chart,
            chart.unwrap_near(chart.to_chart(b)?, a_chart),
            chart.unwrap_near(chart.to_chart(c)?, a_chart),
        ];
        let limits = Aabb2::from_points(coordinates);
        if periodic <= 0.0 {
            projected.push(coordinates);
            continue;
        }
        if limits.extent().x <= 128.0 * f64::EPSILON * limits.center().x.abs().max(1.0) {
            // An end cap perpendicular to the cylinder axis has zero area.
            continue;
        }
        if limits.extent().y > periodic / 2.0 || !coordinates[1..].iter().all(|q| q.is_finite()) {
            return Err(Plane2dError::Topology(
                "a silhouette triangle crosses the cylinder axis",
            ));
        }
        let mut ring = vec![a_chart];
        for [from, to] in [[0, 1], [1, 2], [2, 0]] {
            let a = triangle[from];
            let b = triangle[to];
            // Sample a shared mesh edge in the same direction from either
            // incident facet so the projected triangles meet at their edge.
            if a.to_array()
                .partial_cmp(&b.to_array())
                .is_some_and(|order| order.is_gt())
            {
                let mut edge = vec![coordinates[to]];
                correction = correction.max(sample_edge(
                    chart,
                    standard,
                    [b, a],
                    [coordinates[to], coordinates[from]],
                    tolerance,
                    &mut edge,
                )?);
                ring.extend(edge.into_iter().rev().skip(1));
            } else {
                correction = correction.max(sample_edge(
                    chart,
                    standard,
                    [a, b],
                    [coordinates[from], coordinates[to]],
                    tolerance,
                    &mut ring,
                )?);
            }
        }
        let principal = Point2::new(0.0, periodic / 2.0);
        angles.extend(ring.iter().map(|&q| chart.unwrap_near(q, principal).y));
        bounds = bounds.union(&Aabb2::from_points(&ring));
        let center = chart.unwrap_near(chart.to_chart((a + b + c) / 3.0)?, limits.center());
        // A curved projected ring can be concave. Its fan is valid only
        // when every boundary edge sees the center on the same side.
        let mut positive = false;
        let mut negative = false;
        for edge in ring.windows(2) {
            let [a, b] = [edge[0] - center, edge[1] - center];
            let turn = a.perp_dot(b);
            let roundoff = 64.0 * f64::EPSILON * a.length() * b.length();
            positive |= turn > roundoff;
            negative |= turn < -roundoff;
        }
        if positive && negative {
            return Err(Plane2dError::Resolution(
                "a curved cylinder facet needs finer tessellation for a certified silhouette",
            ));
        }
        projected.extend(ring.windows(2).map(|edge| [center, edge[0], edge[1]]));
    }

    let window = if periodic > 0.0 && !bounds.is_empty() {
        let center = chart
            .unwrap_near(
                Point2::new(0.0, angle_center(&mut angles, periodic)),
                Point2::ZERO,
            )
            .y;
        let expansion = pad + 32.0 * tolerance + correction;
        let window = Aabb2 {
            min: Point2::new(bounds.min.x - expansion, center - periodic / 2.0),
            max: Point2::new(bounds.max.x + expansion, center + periodic / 2.0),
        };
        let extended = window.expanded(expansion);
        let mut translated = Vec::new();
        let grid = tolerance / 4096.0;
        for triangle in projected.drain(..) {
            let limits = Aabb2::from_points(triangle);
            let min = ((extended.min.y - limits.max.y) / periodic).ceil();
            let max = ((extended.max.y - limits.min.y) / periodic).floor();
            if !min.is_finite() || !max.is_finite() || max - min > 128.0 {
                return Err(Plane2dError::Resolution(
                    "silhouette offset spans too many chart turns",
                ));
            }
            for turn in min as i64..=max as i64 {
                translated.push(triangle.map(|q| {
                    let shifted = q + Vec2::new(0.0, turn as f64 * periodic);
                    // Different branch lifts can differ by roundoff. Use a
                    // small common grid to keep shared seam vertices joined.
                    (shifted / grid).round() * grid
                }));
            }
        }
        projected = translated;
        Some(window)
    } else {
        None
    };
    // Facets that overlap in projection, as folded or nearly upright faces
    // do, can tangle the exact outline. Fall back to a quantized union,
    // whose half-tolerance grid error joins the correction.
    let (region, union_error) = match union_facets(&projected, tolerance) {
        Ok(region) => (region, 0.0),
        Err(Plane2dError::Topology(_)) => (
            Region2::from_projected_triangles(projected, tolerance)?,
            tolerance * 0.5,
        ),
        Err(error) => return Err(error),
    };
    Ok(Shadow {
        region,
        window,
        correction_mm: correction
            + union_error
            + if periodic > 0.0 {
                tolerance / 4096.0
            } else {
                0.0
            },
    })
}

fn projection_geometry(chart: &dyn ChartGeometry) -> Result<StandardChart, Plane2dError> {
    match (chart.standard(), chart.period().unwrap_or(Vec2::ZERO)) {
        (Some(geometry @ StandardChart::Plane(_)), period) if period == Vec2::ZERO => Ok(geometry),
        (Some(geometry @ StandardChart::Cylinder { .. }), period)
            if period.is_finite() && period.x == 0.0 && period.y > 0.0 =>
        {
            Ok(geometry)
        }
        _ => Err(Plane2dError::Resolution(
            "projecting part geometry requires an analytic plane or cylinder chart",
        )),
    }
}

fn angle_center(angles: &mut [f64], period: f64) -> f64 {
    angles.sort_unstable_by(f64::total_cmp);
    let mut lower = angles[angles.len() - 1] - period;
    let mut gap = 0.0;
    let mut center = 0.0;
    for &upper in angles.iter() {
        if upper - lower > gap {
            gap = upper - lower;
            center = upper.midpoint(lower) + period / 2.0;
        }
        lower = upper;
    }
    center
}

fn union_facets(triangles: &[[Point2; 3]], tolerance: f64) -> Result<Region2, Plane2dError> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for &[a, b, c] in triangles {
        let span = (b - a).length_squared().max((c - a).length_squared());
        if (b - a).perp_dot(c - a).abs() <= 64.0 * f64::EPSILON * span {
            continue;
        }
        let start = u32::try_from(vertices.len())
            .ok()
            .and_then(|index| index.checked_add(2).map(|_| index))
            .ok_or(Plane2dError::Resolution("too many projected triangles"))?;
        indices.push([start, start + 1, start + 2]);
        vertices.extend([a, b, c].map(|p| p.extend(0.0)));
    }
    if indices.is_empty() {
        return Ok(Region2::default());
    }
    let face = FaceId(0);
    let mesh = TriMesh::new(
        vertices,
        indices.clone(),
        vec![face; indices.len()],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )?;
    let outline = silhouette(&mesh, Unit3::Z)?;
    let to_projected = outline.part_to_chart.inverse();
    let contours = outline
        .loops
        .into_iter()
        .map(|path| {
            polygon(
                path.points()
                    .iter()
                    .map(|q| {
                        to_projected
                            .apply_point(PointIn::new(q.extend(0.0)))
                            .into_inner()
                            .truncate()
                    })
                    .collect(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    Region2::from_contours(contours, tolerance)
}

/// The chart inverse makes straight edges curved on a cylinder. Sample with
/// a bound on the second derivative of their angular coordinate.
fn sample_edge(
    chart: &dyn ChartGeometry,
    standard: StandardChart,
    [a, b]: [Point3; 2],
    [from, to]: [Point2; 2],
    tolerance: f64,
    output: &mut Vec<Point2>,
) -> Result<f64, Plane2dError> {
    let StandardChart::Cylinder {
        origin,
        radius,
        radial,
        circumferential,
        ..
    } = standard
    else {
        output.push(to);
        return Ok(0.0);
    };
    let transverse = |p: Point3| {
        let p = p - origin;
        Vec2::new(p.dot(radial.get()), p.dot(circumferential.get()))
    };
    let a_radial = transverse(a);
    let b_radial = transverse(b);
    let delta = b_radial - a_radial;
    let span_squared = delta.length_squared();
    let min_radius_squared = if span_squared == 0.0 {
        a_radial.length_squared()
    } else {
        let nearest = a_radial + delta * (-a_radial.dot(delta) / span_squared).clamp(0.0, 1.0);
        nearest.length_squared()
    };
    if !min_radius_squared.is_finite() || min_radius_squared <= 0.0 {
        return Err(Plane2dError::Resolution(
            "a projected edge reaches the cylinder axis",
        ));
    }
    let period = chart.period().map_or(0.0, |period| period.y);
    let axial_roundoff = 64.0 * f64::EPSILON * from.x.abs().max(to.x.abs()).max(1.0);
    let arc_span = (from.y - to.y).abs();
    if arc_span <= 64.0 * f64::EPSILON * period
        || span_squared == 0.0
        || ((from.x - to.x).abs() <= axial_roundoff && arc_span < period / 2.0)
    {
        output.push(to);
        return Ok(0.0);
    }
    let bound = radius * span_squared / (4.0 * min_radius_squared);
    let count = (bound / tolerance).sqrt().ceil().max(1.0);
    if !count.is_finite() || count > 65_536.0 {
        return Err(Plane2dError::Resolution(
            "a projected edge is too close to the cylinder axis",
        ));
    }
    for i in 1..count as usize {
        let t = i as f64 / count;
        output.push(chart.unwrap_near(chart.to_chart(a.lerp(b, t))?, from.lerp(to, t)));
    }
    output.push(to);
    Ok(bound / (count * count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::{CylinderChart, PlaneChart};

    #[test]
    fn part_loop_follows_the_plane_and_refuses_an_edge_on_index() {
        use chipwise_geom::Rigid;

        let path = Polyline3::new(vec![
            Point3::new(2.0, 4.0, 0.0),
            Point3::new(8.0, 4.0, 0.0),
            Point3::new(8.0, 4.0, 3.0),
            Point3::new(2.0, 4.0, 3.0),
            Point3::new(2.0, 4.0, 0.0),
        ])
        .unwrap();
        let side = PlaneChart::new(
            Rigid::from_axes(Point3::new(1.0, 4.0, 2.0), Unit3::X, Unit3::Z, 1e-9).unwrap(),
        );
        let region = edge_loop(&side, &path, 1e-5).unwrap().0;
        assert!(region.bounds().min.distance(Point2::new(1.0, -2.0)) < 1e-8);
        assert!(region.bounds().max.distance(Point2::new(7.0, 1.0)) < 1e-8);
        let t = std::f64::consts::FRAC_1_SQRT_2;
        let x = Unit3::new(Point3::new(t, t, 0.0)).unwrap();
        let y = Unit3::new(Point3::new(-t, t, 0.0)).unwrap();
        let edge_on = PlaneChart::new(Rigid::from_axes(Point3::ZERO, x, y, 1e-9).unwrap());
        assert!(edge_loop(&edge_on, &path, 1e-5).is_err());
    }

    #[test]
    fn part_loop_through_cylinder_axis_has_no_certified_projection() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 10.0, Unit3::Z).unwrap();
        let path = Polyline3::new(vec![
            Point3::new(0.0, 0.0, 10.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 1.0, 10.0),
            Point3::new(0.0, 0.0, 10.0),
        ])
        .unwrap();
        assert!(matches!(
            edge_loop(&chart, &path, 1.0e-5),
            Err(Plane2dError::Resolution(
                "a projected edge reaches the cylinder axis"
            ))
        ));
    }

    #[test]
    fn cylinder_silhouette_rejects_a_fan_that_overfills_a_curved_facet() {
        let chart = CylinderChart::with_seam(Point3::ZERO, Unit3::X, 10.0, Unit3::Y).unwrap();
        let triangle = [
            Point3::new(-0.13271, -0.03016, 0.36291),
            Point3::new(-0.86029, 0.05817, 0.02785),
            Point3::new(-0.81857, -0.37351, 1.10991),
        ];
        assert!(matches!(
            shadow(&chart, [triangle], 0.0, 1.0e-5),
            Err(Plane2dError::Resolution(
                "a curved cylinder facet needs finer tessellation for a certified silhouette"
            ))
        ));
    }
}
