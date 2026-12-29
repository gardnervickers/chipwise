//! Local relative curvature of the surface and the swept cutter.

use std::collections::BTreeMap;

use chipwise_camcore::{
    axis::{AxisCtx, AxisEnv, AxisPolicy, PassPoint},
    pattern::{PassInfo, PatternCtx},
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Point3, SurfaceHint, TriMesh, Unit3, Vec3};

#[derive(Clone, Copy)]
pub(super) struct Nose {
    radius: f64,
    corner: f64,
}

impl Nose {
    pub fn new(cutter: &Cutter) -> Option<Self> {
        let (radius, corner) = match *cutter.shape() {
            CutterShape::Ball { diameter } => (diameter / 2.0, diameter / 2.0),
            CutterShape::Bull {
                diameter,
                corner_radius,
            } => (diameter / 2.0, corner_radius),
            _ => return None,
        };
        (corner > 0.0).then_some(Self { radius, corner })
    }

    pub fn nominal_spacing(self, cusp: f64) -> f64 {
        (8.0 * cusp * self.corner).sqrt()
    }

    pub fn tip(self, point: Point3, normal: Unit3, axis: Unit3) -> Point3 {
        let n = normal.get();
        let a = axis.get();
        let radial = (n - n.dot(a) * a).try_normalize().unwrap_or(Vec3::ZERO);
        point + self.corner * (n - a) + (self.radius - self.corner) * radial
    }

    fn curvature(self, normal: Unit3, cross: Unit3, axis: Unit3) -> Option<Form> {
        if self.radius == self.corner {
            return Some(Form::isotropic(self.corner.recip()));
        }
        let n = normal.get();
        let a = axis.get();
        let cosine = a.dot(n);
        let tilt = a - cosine * n;
        let sine = tilt.length();
        if sine <= 1e-6 || cosine <= 1e-6 {
            return None;
        }
        let hoop = sine / (self.radius - self.corner + self.corner * sine);
        Some(Form::isotropic(hoop).add(Form::along(
            self.corner.recip() - hoop,
            tilt / sine,
            normal,
            cross,
        )))
    }
}

#[derive(Clone, Copy, Default)]
struct Form {
    cross: f64,
    feed: f64,
    mixed: f64,
}

impl Form {
    fn isotropic(k: f64) -> Self {
        Self {
            cross: k,
            feed: k,
            mixed: 0.0,
        }
    }

    fn along(k: f64, direction: Vec3, normal: Unit3, cross: Unit3) -> Self {
        let x = cross.get().dot(direction);
        let y = normal.get().cross(cross.get()).dot(direction);
        Self {
            cross: k * x * x,
            feed: k * y * y,
            mixed: k * x * y,
        }
    }

    fn add(self, other: Self) -> Self {
        Self {
            cross: self.cross + other.cross,
            feed: self.feed + other.feed,
            mixed: self.mixed + other.mixed,
        }
    }

    fn swept(self) -> Option<f64> {
        // Minimize the combined height quadratic along the feed direction.
        let k = self.cross - self.mixed * self.mixed / self.feed;
        (self.feed > 1e-8 && k > 1e-8).then_some(k)
    }
}

pub(super) struct Surface<'a> {
    pub mesh: &'a TriMesh,
    hints: BTreeMap<chipwise_geom::FaceId, SurfaceHint>,
    vertex_hints: Vec<SurfaceHint>,
    normals: Vec<Option<Unit3>>,
}

impl<'a> Surface<'a> {
    pub fn new(mesh: &'a TriMesh) -> Self {
        let hints: BTreeMap<_, _> = mesh
            .faces()
            .iter()
            .map(|face| (face.id, face.hint))
            .collect();
        let mut vertex_hints = vec![SurfaceHint::Freeform; mesh.vertices().len()];
        let mut max_area = vec![0.0; mesh.vertices().len()];
        for (i, triangle) in mesh.triangles().iter().enumerate() {
            let area = mesh.triangle_area(i as u32).unwrap_or(0.0);
            let hint = hints[&mesh.face_of()[i]];
            for &vertex in triangle {
                let index = vertex as usize;
                if area > max_area[index] {
                    vertex_hints[index] = hint;
                    max_area[index] = area;
                }
            }
        }
        let normals = mesh
            .vertices()
            .iter()
            .enumerate()
            .map(|(i, &point)| {
                let reference = mesh.vertex_pseudo_normal(i as u32)?;
                Some(analytic_normal(vertex_hints[i], point, reference))
            })
            .collect();
        Self {
            mesh,
            hints,
            vertex_hints,
            normals,
        }
    }

    pub fn normal(&self, hit: &chipwise_geom::bvh::ClosestHit) -> Unit3 {
        analytic_normal(
            self.hints[&hit.face],
            hit.point,
            hit.pseudo_normal(self.mesh).unwrap_or(hit.normal),
        )
    }

    pub fn scale(
        &self,
        ctx: &PatternCtx<'_>,
        field: &[f64],
        axis: MetricAxis<'_>,
        nose: Nose,
        cusp: f64,
    ) -> Result<(Vec<f64>, usize), String> {
        let nominal = nose.nominal_spacing(cusp);
        let mut gradient = vec![Vec3::ZERO; field.len()];
        let mut neighbors = vec![Vec::new(); field.len()];
        for (i, &[a, b, c]) in self.mesh.triangles().iter().enumerate() {
            let Some(n) = self.mesh.triangle_normal(i as u32) else {
                continue;
            };
            let [a, b, c] = [a as usize, b as usize, c as usize];
            let [pa, pb, pc] = [a, b, c].map(|v| self.mesh.vertices()[v]);
            let integral = n
                .get()
                .cross((pa - pc) * (field[b] - field[a]) + (pb - pa) * (field[c] - field[a]));
            for [i, j, k] in [[a, b, c], [b, c, a], [c, a, b]] {
                gradient[i] += integral;
                if self.vertex_hints[i] == SurfaceHint::Freeform {
                    neighbors[i].extend([j, k]);
                }
            }
        }
        let mut limited = 0;
        let mut scale = vec![nominal.recip(); field.len()];
        for (i, &point) in self.mesh.vertices().iter().enumerate() {
            if i % 1024 == 0 && ctx.cancellation.is_cancelled() {
                return Err("Scallop planning was cancelled.".into());
            }
            let Some(n) = self.normals[i] else { continue };
            let tangent = gradient[i] - gradient[i].dot(n.get()) * n.get();
            let cross = Unit3::new(tangent).unwrap_or_else(|| {
                let u = n.get().any_orthonormal_vector();
                Unit3::new(u).unwrap()
            });
            let feed = Unit3::new(n.get().cross(cross.get())).unwrap();
            let spindle = axis.at(ctx, point, n, feed, PassInfo::cut(0, ctx.depth), field[i])?;
            let form = analytic_form(self.vertex_hints[i], point, n, cross)
                .or_else(|| {
                    fit(
                        self.mesh.vertices(),
                        &self.normals,
                        i,
                        &mut neighbors[i],
                        n,
                        cross,
                    )
                })
                .unwrap_or_default();
            let width = nose
                .curvature(n, cross, spindle)
                .and_then(|cutter| cutter.add(form).swept())
                .map(|curvature| (8.0 * cusp / curvature).sqrt());
            let bounded = width
                .unwrap_or(nominal)
                .clamp(nominal * 0.25, nominal * 4.0);
            limited += usize::from(width != Some(bounded));
            scale[i] = bounded.recip();
        }
        Ok((scale, limited))
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct MetricAxis<'a> {
    pub policy: Option<&'a dyn AxisPolicy>,
    pub env: Option<AxisEnv<'a>>,
}

impl MetricAxis<'_> {
    pub fn at(
        self,
        ctx: &PatternCtx<'_>,
        point: Point3,
        normal: Unit3,
        feed: Unit3,
        pass: PassInfo,
        parameter: f64,
    ) -> Result<Unit3, String> {
        let q = ctx
            .chart
            .to_chart(point)
            .map_err(|error| error.to_string())?;
        let chart_normal = ctx
            .chart
            .nominal_axis(q, ctx.depth)
            .map_err(|error| error.to_string())?;
        let Some(policy) = self.policy else {
            return Ok(chart_normal);
        };
        let at = PassPoint {
            guide: point,
            guide_parameter: parameter,
            pass,
            previous_axis: None,
            tip: Some(point),
            chart_point: Some(q),
            chart_normal,
            feed_direction: feed,
            contact_normal: Some(normal),
        };
        let axis = policy
            .try_axis(
                &at,
                &AxisCtx {
                    cutter: ctx.cutter,
                    tolerance: ctx.tolerance,
                    env: self.env,
                },
            )
            .map_err(|error| error.to_string())?
            .desired;
        if let Some(env) = self.env {
            let projection = env.admissible.project(axis);
            if !projection.error_rad.is_finite() {
                return Err("The active tool axis has no reachable machine orientation.".into());
            }
            Ok(projection.axis)
        } else {
            Ok(axis)
        }
    }
}

fn radial(point: Vec3, axis: Unit3) -> Option<Unit3> {
    Unit3::new(point - point.dot(axis.get()) * axis.get())
}

fn aligned(candidate: Vec3, reference: Unit3) -> Unit3 {
    let candidate = if candidate.dot(reference.get()) < 0.0 {
        -candidate
    } else {
        candidate
    };
    Unit3::new(candidate).unwrap_or(reference)
}

pub(crate) fn analytic_normal(hint: SurfaceHint, point: Point3, reference: Unit3) -> Unit3 {
    let n = match hint {
        SurfaceHint::Plane { normal, .. } => normal.get(),
        SurfaceHint::Sphere { center, .. } => point - center,
        SurfaceHint::Cylinder {
            axis_point, axis, ..
        } => {
            let delta = point - axis_point;
            delta - delta.dot(axis.get()) * axis.get()
        }
        SurfaceHint::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let Some(r) = radial(point - apex, axis) else {
                return reference;
            };
            r.get() * half_angle.cos() - axis.get() * half_angle.sin()
        }
        SurfaceHint::Torus {
            center,
            axis,
            major_mm,
            ..
        } => {
            let Some(r) = radial(point - center, axis) else {
                return reference;
            };
            point - center - major_mm * r.get()
        }
        SurfaceHint::Freeform => return reference,
    };
    aligned(n, reference)
}

fn analytic_form(hint: SurfaceHint, point: Point3, n: Unit3, cross: Unit3) -> Option<Form> {
    let hoop = |axis: Unit3, r: Unit3, k: f64| Form::along(k, axis.get().cross(r.get()), n, cross);
    let sign = |direction: Vec3| {
        if direction.dot(n.get()) < 0.0 {
            -1.0
        } else {
            1.0
        }
    };
    Some(match hint {
        SurfaceHint::Plane { .. } => Form::default(),
        SurfaceHint::Sphere { center, radius_mm } => {
            Form::isotropic(sign(point - center) / radius_mm)
        }
        SurfaceHint::Cylinder {
            axis_point,
            axis,
            radius_mm,
        } => {
            let r = radial(point - axis_point, axis)?;
            hoop(axis, r, sign(r.get()) / radius_mm)
        }
        SurfaceHint::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let p = point - apex;
            let r = radial(p, axis)?;
            hoop(axis, r, sign(r.get()) * half_angle.cos() / p.dot(r.get()))
        }
        SurfaceHint::Torus {
            center,
            axis,
            major_mm,
            minor_mm,
        } => {
            let p = point - center;
            let r = radial(p, axis)?;
            let meridian = Unit3::new(p - major_mm * r.get())?;
            let orientation = sign(meridian.get());
            let around = orientation * meridian.get().dot(r.get()) / p.dot(r.get());
            Form::isotropic(orientation / minor_mm).add(hoop(
                axis,
                r,
                around - orientation / minor_mm,
            ))
        }
        SurfaceHint::Freeform => return None,
    })
}

fn fit(
    points: &[Point3],
    normals: &[Option<Unit3>],
    i: usize,
    neighbors: &mut Vec<usize>,
    normal: Unit3,
    cross: Unit3,
) -> Option<Form> {
    neighbors.sort_unstable();
    neighbors.dedup();
    let n = normal.get();
    let c = cross.get();
    let f = n.cross(c);
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    let (mut ax, mut ay, mut bx, mut by) = (0.0, 0.0, 0.0, 0.0);
    for &j in neighbors.iter() {
        let Some(other) = normals[j] else { continue };
        if n.dot(other.get()) < 0.906307787 {
            continue;
        }
        let delta = points[j] - points[i];
        let (x, y) = (c.dot(delta), f.dot(delta));
        let len2 = x * x + y * y;
        if len2 <= f64::EPSILON {
            continue;
        }
        let w = len2.recip();
        let change = other.get() - n;
        let (u, v) = (c.dot(change), f.dot(change));
        xx += w * x * x;
        xy += w * x * y;
        yy += w * y * y;
        ax += w * u * x;
        ay += w * u * y;
        bx += w * v * x;
        by += w * v * y;
    }
    let det = xx * yy - xy * xy;
    (det > 1e-4 * (xx + yy).powi(2)).then(|| Form {
        cross: (ax * yy - ay * xy) / det,
        feed: (by * xx - bx * xy) / det,
        mixed: 0.5 * (ay * xx - ax * xy + bx * yy - by * xy) / det,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilt_uses_swept_envelope_over_normal_section() {
        let nose = Nose {
            radius: 5.0,
            corner: 1.0,
        };
        let tilt = 20.0_f64.to_radians();
        let spindle = Unit3::new(Vec3::new(
            tilt.sin(),
            tilt.sin(),
            2.0_f64.sqrt() * tilt.cos(),
        ))
        .unwrap();
        let form = nose.curvature(Unit3::Z, Unit3::X, spindle).unwrap();
        let azimuthal = tilt.sin() / (4.0 + tilt.sin());
        let section = (1.0 + azimuthal) / 2.0;
        assert!((form.cross - section).abs() < 1e-12);
        assert!((form.swept().unwrap() - azimuthal / section).abs() < 1e-12);
    }
}
