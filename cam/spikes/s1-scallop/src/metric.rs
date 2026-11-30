//! Local scallop spacing from the cross-feed direction of the first solve.

use crate::{Tool, cases::Case};
use chipwise_geom::{TriMesh, Vec3};
use serde_json::{Value, json};

pub struct Spacing {
    pub uniform_mm: f64,
    /// Conformal multiplier in inverse millimetres. An interval of one in the
    /// weighted field gives one local stepover.
    pub scale: Vec<f64>,
    pub diagnostics: Value,
}

#[derive(Clone, Copy)]
struct Curvature {
    cross: f64,
    feed: f64,
    mixed: f64,
}

impl Curvature {
    fn diagonal(value: f64) -> Self {
        Self {
            cross: value,
            feed: value,
            mixed: 0.0,
        }
    }

    fn add(self, rhs: Self) -> Self {
        Self {
            cross: self.cross + rhs.cross,
            feed: self.feed + rhs.feed,
            mixed: self.mixed + rhs.mixed,
        }
    }

    // Minimize the combined height quadratic over travel along the feed.
    fn swept_cross(self) -> Option<f64> {
        (self.feed > 1e-8).then(|| self.cross - self.mixed * self.mixed / self.feed)
    }
}

fn tool_curvature(tool: Tool, normal: Vec3, cross: Vec3) -> Option<Curvature> {
    match tool {
        Tool::Ball { radius } => Some(Curvature::diagonal(radius.recip())),
        Tool::Bull { radius, corner, .. } => {
            let axis = tool.axis();
            let cos = axis.dot(normal);
            let transverse = axis - normal * cos;
            let sin = transverse.length();
            if sin < 1e-6 || cos <= 1e-6 {
                return None;
            }

            // The cutter contact is on the corner torus. Its meridian lies
            // in the plane of the surface normal and the spindle direction.
            let meridian = transverse / sin;
            let feed = normal.cross(cross);
            let m_cross = meridian.dot(cross);
            let m_feed = meridian.dot(feed);
            let azimuthal = sin / (radius - corner + corner * sin);
            let difference = corner.recip() - azimuthal;
            Some(Curvature {
                cross: azimuthal + difference * m_cross * m_cross,
                feed: azimuthal + difference * m_feed * m_feed,
                mixed: difference * m_cross * m_feed,
            })
        }
    }
}

fn spacing_from_curvature(cusp: f64, curvature: f64) -> f64 {
    (8.0 * cusp / curvature).sqrt()
}

pub fn flat_spacing(case: &Case) -> f64 {
    let curvature = tool_curvature(case.id.tool(), Vec3::Z, Vec3::X)
        .expect("fixed coupon tool has a smooth design contact on a horizontal plane");
    spacing_from_curvature(case.id.cusp(), curvature.cross)
}

pub fn spacing(case: &Case, field: &[f64]) -> Result<Spacing, String> {
    compute(case, field, false)
}

pub fn spacing_swept(case: &Case, field: &[f64]) -> Result<Spacing, String> {
    compute(case, field, true)
}

fn compute(case: &Case, field: &[f64], swept: bool) -> Result<Spacing, String> {
    let mesh = &case.mesh;
    if field.len() != mesh.vertices().len() || field.iter().any(|value| !value.is_finite()) {
        return Err("spacing requires one finite first-pass field value per working vertex".into());
    }

    let tool = case.id.tool();
    let height = case.id.cusp();
    let uniform_mm = flat_spacing(case);
    let mut gradients = vec![Vec3::ZERO; field.len()];
    let mut area_twice = vec![0.0; field.len()];
    let mut neighbors = vec![Vec::<u32>::new(); field.len()];
    let mesh_normals = mesh
        .vertices()
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            case.normal(p)
                .or_else(|| mesh.vertex_pseudo_normal(i as u32).map(|n| n.get()))
        })
        .collect::<Vec<_>>();

    for (face, &[a, b, c]) in mesh.triangles().iter().enumerate() {
        let Some(normal) = mesh.triangle_normal(face as u32).map(|n| n.get()) else {
            continue;
        };
        let [a, b, c] = [a as usize, b as usize, c as usize];
        let [pa, pb, pc] = [mesh.vertices()[a], mesh.vertices()[b], mesh.vertices()[c]];
        // This is twice the area integral of the face gradient. The
        // integrated form avoids dividing by the area of a sliver.
        let integral =
            normal.cross((pa - pc) * (field[b] - field[a]) + (pb - pa) * (field[c] - field[a]));
        let area = mesh.triangle_area(face as u32).unwrap_or(0.0);
        for vertex in [a, b, c] {
            gradients[vertex] += integral;
            area_twice[vertex] += 2.0 * area;
        }
        for (vertex, other) in [(a, b), (a, c), (b, a), (b, c), (c, a), (c, b)] {
            neighbors[vertex].push(other as u32);
        }
    }

    let mut missing_normal = 0;
    let mut ambiguous_cross = 0;
    let mut missing_curvature = 0;
    let mut failed_support = 0;
    let mut section_no_fit = 0;
    let mut swept_no_fit = 0;
    let mut clamped = 0;
    let mut fitted_scales = Vec::with_capacity(field.len());
    let mut spacing_mm = Vec::with_capacity(field.len());
    let mut surface_curvature = Vec::with_capacity(field.len());
    let mut tool_radii = Vec::with_capacity(field.len());
    let mut tool_swept_radii = Vec::with_capacity(field.len());
    let mut gradient_norm = Vec::with_capacity(field.len());

    for (i, &point) in mesh.vertices().iter().enumerate() {
        let mut width = uniform_mm;
        if let Some(normal) = mesh_normals[i] {
            let projected = gradients[i] - normal * gradients[i].dot(normal);
            let magnitude = projected.length() / area_twice[i].max(f64::MIN_POSITIVE);
            let cross = if magnitude >= 1e-6 {
                projected.normalize()
            } else {
                ambiguous_cross += 1;
                Vec3::X
                    .reject_from_normalized(normal)
                    .try_normalize()
                    .unwrap_or_else(|| Vec3::Y.reject_from_normalized(normal).normalize())
            };
            gradient_norm.push(magnitude);

            let next = &mut neighbors[i];
            next.sort_unstable();
            next.dedup();
            let surface = analytic(case, point, normal, cross)
                .or_else(|| fit_normals(mesh, &mesh_normals, i, normal, cross, next));
            let surface = surface.unwrap_or_else(|| {
                missing_curvature += 1;
                Curvature::diagonal(0.0)
            });
            surface_curvature.push(surface.cross);

            if let Some(cutter) = tool_curvature(tool, normal, cross) {
                tool_radii.push(cutter.cross.recip());
                if let Some(curvature) = cutter.swept_cross().filter(|&k| k > 1e-8) {
                    tool_swept_radii.push(curvature.recip());
                }
                let combined = cutter.add(surface);
                let section = (combined.cross > 1e-8).then_some(combined.cross);
                let envelope = combined.swept_cross().filter(|&k| k > 1e-8);
                section_no_fit += usize::from(section.is_none());
                swept_no_fit += usize::from(envelope.is_none());
                if let Some(curvature) = if swept { envelope } else { section } {
                    let raw = spacing_from_curvature(height, curvature);
                    // The local quadratic expansion loses its validity close
                    // to zero relative curvature. Bound extreme scale and
                    // report every usage instead of creating very long jumps.
                    width = raw.clamp(0.25 * uniform_mm, 4.0 * uniform_mm);
                    clamped += usize::from(raw != width);
                }
            } else {
                failed_support += 1;
            }
        } else {
            missing_normal += 1;
        }
        spacing_mm.push(width);
        fitted_scales.push(width.recip());
    }

    Ok(Spacing {
        uniform_mm,
        scale: fitted_scales,
        diagnostics: json!({
            "model": if swept { "swept_envelope_quadratic" } else { "normal_section_quadratic" },
            "curvature_sign": "positive toward the cutter on convex outward surfaces",
            "uniform_mm": uniform_mm,
            "local_spacing_mm": distribution(&mut spacing_mm),
            "section_tool_radius_mm": distribution(&mut tool_radii),
            "swept_tool_radius_mm": distribution(&mut tool_swept_radii),
            "surface_cross_curvature_per_mm": distribution(&mut surface_curvature),
            "gradient_norm": distribution(&mut gradient_norm),
            "missing_normal_vertices": missing_normal,
            "ambiguous_cross_direction_vertices": ambiguous_cross,
            "unknown_surface_curvature_vertices_flat_proxy": missing_curvature,
            "unsupported_torus_contact_vertices_uniform_proxy": failed_support,
            "section_nonpositive_relative_curvature_vertices": section_no_fit,
            "swept_nonpositive_relative_curvature_vertices": swept_no_fit,
            "relative_curvature_width_clamp_vertices": clamped,
        }),
    })
}

fn analytic(case: &Case, point: Vec3, normal: Vec3, cross: Vec3) -> Option<Curvature> {
    let feed = normal.cross(cross);
    let cross_curvature = case.curvature(point, cross)?;
    let feed_curvature = case.curvature(point, feed)?;
    let diagonal_curvature = case.curvature(point, (cross + feed).normalize())?;
    Some(Curvature {
        cross: cross_curvature,
        feed: feed_curvature,
        mixed: diagonal_curvature - 0.5 * (cross_curvature + feed_curvature),
    })
}

// Fit the change in normal over the tangent plane using the one-ring of the
// original mesh. Positive derivative corresponds to an outward convex form.
// This is a fixture estimator with no bound on B-rep curvature error.
fn fit_normals(
    mesh: &TriMesh,
    normals: &[Option<Vec3>],
    vertex: usize,
    normal: Vec3,
    cross: Vec3,
    neighbors: &[u32],
) -> Option<Curvature> {
    let feed = normal.cross(cross);
    let mut xx = 0.0;
    let mut xy = 0.0;
    let mut yy = 0.0;
    let mut ax = 0.0;
    let mut ay = 0.0;
    let mut bx = 0.0;
    let mut by = 0.0;

    for &j in neighbors {
        let j = j as usize;
        let Some(other) = normals[j] else {
            continue;
        };
        if normal.dot(other) < 25.0_f64.to_radians().cos() {
            continue;
        }
        let delta = mesh.vertices()[j] - mesh.vertices()[vertex];
        let x = cross.dot(delta);
        let y = feed.dot(delta);
        let length_squared = x * x + y * y;
        if length_squared < 1e-10 {
            continue;
        }
        let weight = length_squared.max(0.05_f64.powi(2)).recip();
        let dn = other - normal;
        let dx = dn.dot(cross);
        let dy = dn.dot(feed);
        xx += weight * x * x;
        xy += weight * x * y;
        yy += weight * y * y;
        ax += weight * dx * x;
        ay += weight * dx * y;
        bx += weight * dy * x;
        by += weight * dy * y;
    }

    let det = xx * yy - xy * xy;
    if det <= 1e-4 * (xx + yy).powi(2) {
        return None;
    }
    Some(Curvature {
        cross: (ax * yy - ay * xy) / det,
        feed: (by * xx - bx * xy) / det,
        mixed: 0.5 * (ay * xx - ax * xy + bx * yy - by * xy) / det,
    })
}

fn distribution(data: &mut [f64]) -> Value {
    if data.is_empty() {
        return Value::Null;
    }
    data.sort_unstable_by(f64::total_cmp);
    let at = |q| data[(q * (data.len() - 1) as f64) as usize];
    json!({"min": at(0.0), "p05": at(0.05), "p50": at(0.50), "p95": at(0.95), "max": at(1.0)})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sphere_ball_flat_and_convex_spacing() {
        let cutter = tool_curvature(Tool::Ball { radius: 3.0 }, Vec3::Z, Vec3::X).unwrap();
        assert!((spacing_from_curvature(0.01, cutter.cross) - 0.24_f64.sqrt()).abs() < 1e-12);
        let on_sphere = cutter.add(Curvature::diagonal(1.0 / 30.0));
        assert!(
            spacing_from_curvature(0.01, on_sphere.cross)
                < spacing_from_curvature(0.01, cutter.cross)
        );
    }

    #[test]
    fn tilted_bull_section_and_envelope_are_distinct_on_a_plane() {
        let tilt_rad = 20.0_f64.to_radians();
        let bull = Tool::Bull {
            radius: 5.0,
            corner: 1.0,
            tilt_rad,
        };
        let azimuthal = tilt_rad.sin() / (4.0 + tilt_rad.sin());
        let form = tool_curvature(bull, Vec3::Z, Vec3::X).unwrap();
        let section = 0.5 * (1.0 + azimuthal);
        let envelope = azimuthal / section;
        assert!((form.cross - section).abs() < 1e-12);
        assert!((form.swept_cross().unwrap() - envelope).abs() < 1e-12);
        assert!(form.cross > form.swept_cross().unwrap());
    }
}
