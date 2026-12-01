//! Resolve a policy's contact normal without changing the locate witness.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_contact::{ContactFeature, LocateContact};
use chipwise_cutter::CutterShape;
use chipwise_geom::{FaceId, Point3, SurfaceHint, TriMesh, Unit3};

use super::{OpInput, PlanEnv, phong::PhongNormals};

#[derive(Default)]
pub(super) struct ContactNormals {
    phong: Option<PhongNormals>,
    ball_radius: f64,
    spheres: BTreeMap<FaceId, Sphere>,
    trim_edges: BTreeSet<[u32; 2]>,
    trim_vertices: BTreeSet<u32>,
    pub deviation_mm: f64,
}

#[derive(Clone, Copy, PartialEq)]
struct Sphere {
    center: Point3,
    radius: f64,
}

impl ContactNormals {
    pub(super) fn uses_mesh_reference(&self) -> bool {
        self.phong.is_some() && self.spheres.is_empty()
    }

    pub(super) fn smoothed_facet_bound_rad(&self) -> Option<f64> {
        self.phong
            .as_ref()
            .map(PhongNormals::max_facet_deviation_rad)
    }

    pub(super) fn prepare(
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        available_mm: f64,
        crease_angle_rad: Option<f64>,
    ) -> Self {
        if !job.policy.needs_contact_normal() || job.policy.controls_contact(env.assembly.cutter())
        {
            return Self::default();
        }
        let mut normals = Self {
            phong: crease_angle_rad.map(|angle| PhongNormals::prepare(env.part, angle)),
            ..Self::default()
        };
        if !job.policy.prefers_source_normal() || available_mm <= 0.0 {
            return normals;
        }
        let CutterShape::Ball { diameter } = env.assembly.cutter().shape() else {
            return normals;
        };
        normals.ball_radius = diameter / 2.0;
        for face in env.part.faces() {
            if let SurfaceHint::Sphere { center, radius_mm } = face.hint
                && let Some(deviation) =
                    sphere_deviation(env.part, face.id, center, radius_mm, available_mm)
            {
                normals.spheres.insert(
                    face.id,
                    Sphere {
                        center,
                        radius: radius_mm,
                    },
                );
                normals.deviation_mm = normals.deviation_mm.max(deviation);
            }
        }
        if !normals.spheres.is_empty() {
            normals.find_trims(env.part);
        }
        normals
    }

    fn find_trims(&mut self, mesh: &TriMesh) {
        // At a shared witness the locator can report any incident triangle.
        // A source normal is consistent there only if all faces agree.
        let mut first = vec![None; mesh.vertices().len()];
        for (triangle, face) in mesh.triangles().iter().zip(mesh.face_of()) {
            for &vertex in triangle {
                let previous = first[vertex as usize].get_or_insert(*face);
                if self.spheres.get(previous) != self.spheres.get(face) {
                    self.trim_vertices.insert(vertex);
                }
            }
        }
        for edge in mesh.edge_adjacency() {
            let mut incident = edge
                .uses
                .iter()
                .map(|side| self.spheres.get(&mesh.face_of()[side.triangle as usize]));
            if let Some(sphere) = incident.next()
                && (edge.uses.len() == 1 || incident.any(|other| other != sphere))
            {
                self.trim_edges.insert(edge.vertices);
                self.trim_vertices.extend(edge.vertices);
            }
        }
    }

    pub(super) fn at(&self, mesh: &TriMesh, axis: Unit3, contact: &LocateContact) -> Option<Unit3> {
        let cutter_normal = contact.tool_normal.map(|normal| -normal);
        let faces_cutter =
            |normal: Unit3| cutter_normal.is_none_or(|cutter| normal.get().dot(cutter.get()) > 0.0);
        let sphere_normal = || {
            // The nose arc is the first band. Offset allowance expands it
            // without moving its center relative to the programmed tip.
            if self.spheres.is_empty() || contact.band_index != Some(0) {
                return None;
            }
            let face = mesh.face_of().get(contact.triangle? as usize)?;
            let sphere = self.spheres.get(face)?;
            let on_trim = match contact.feature {
                ContactFeature::Facet => false,
                ContactFeature::Edge(edge) => self.trim_edges.contains(&edge),
                ContactFeature::Vertex(vertex) => self.trim_vertices.contains(&vertex),
            };
            if on_trim {
                return None;
            }
            Unit3::new((contact.tip - sphere.center) + self.ball_radius * axis.get())
        };
        sphere_normal()
            .filter(|normal| faces_cutter(*normal))
            .or_else(|| {
                self.phong
                    .as_ref()?
                    .at(mesh, contact)
                    .filter(|normal| faces_cutter(*normal))
            })
            .or(cutter_normal)
    }
}

fn sphere_deviation(
    mesh: &TriMesh,
    face: FaceId,
    center: Point3,
    radius: f64,
    available_mm: f64,
) -> Option<f64> {
    let ranges = mesh.face_triangle_ranges(face);
    if !center.is_finite() || !radius.is_finite() || radius <= 0.0 || ranges.is_empty() {
        return None;
    }
    let mut bound: f64 = 0.0;
    for index in ranges.iter().cloned().flatten() {
        let vertices = mesh.triangle(index)?;
        let [a, b, c] = vertices.map(|vertex| vertex - center);
        let radial = Unit3::new(a / 3.0 + b / 3.0 + c / 3.0)?.get();
        let normal = mesh.triangle_normal(index)?.get();
        if [a, b, c].iter().any(|v| v.dot(normal) <= 0.0) {
            return None;
        }
        // A convex combination's norm is at most the largest vertex radius.
        // Its projection onto the radial direction bounds its norm below.
        let lower = a.dot(radial).min(b.dot(radial)).min(c.dot(radial));
        let upper = a.length().max(b.length()).max(c.length());
        let coordinate = vertices
            .iter()
            .map(|v| v.abs().max_element())
            .fold(center.abs().max_element(), f64::max);
        let roundoff = (32.0 * f64::EPSILON) * coordinate.max(radius);
        let deviation = (radius - lower).max(upper - radius).max(0.0) + roundoff;
        if !deviation.is_finite() || deviation > available_mm {
            return None;
        }
        bound = bound.max(deviation);
    }
    Some(bound)
}
