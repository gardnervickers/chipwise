//! Reuse axial mesh support when a motion repeatedly queries a tilted tool.

use std::sync::OnceLock;

use chipwise_geom::{Aabb3, Bvh, Point3, TriMesh, Unit3};

use super::{
    scene::{BoundaryPoint, DistanceSource},
    solid::{MAX_COORDINATE, PlacedTool, Solid},
};

#[derive(Default)]
pub(super) struct AxialCache(OnceLock<Option<AxialBounds>>);

pub(super) struct AxialBounds {
    axis: Unit3,
    min: f64,
    max: f64,
    scale: f64,
}

impl AxialCache {
    pub(super) fn get<'a>(
        &'a self,
        source: &dyn DistanceSource,
        tip: Point3,
        axis: Unit3,
    ) -> Option<&'a AxialBounds> {
        #[cfg(test)]
        if pruning_disabled() {
            return None;
        }
        // Cartesian separation is already cheap. Leave the normal validation
        // path in charge when the mesh could exceed the projection range.
        if axis.get().abs().max_element() == 1.0 {
            return None;
        }
        let mesh = source.boundary_bvh()?.mesh();
        let Aabb3 { min, max } = mesh.bounds();
        let reach = (min - tip).abs().max((max - tip).abs()).max_element();
        if reach > MAX_COORDINATE / 2.0 || mesh.vertices().is_empty() {
            return None;
        }
        let bounds = self
            .0
            .get_or_init(|| {
                let axis = dominant_normal(mesh)?;
                let mut min_projection = f64::INFINITY;
                let mut max_projection = f64::NEG_INFINITY;
                for &vertex in mesh.vertices() {
                    let projection = vertex.dot(axis.get());
                    min_projection = min_projection.min(projection);
                    max_projection = max_projection.max(projection);
                }
                Some(AxialBounds {
                    axis,
                    min: min_projection,
                    max: max_projection,
                    scale: min.abs().max(max.abs()).max_element(),
                })
            })
            .as_ref()?;
        // The normal and planes depend only on the mesh, so concurrent poses
        // cannot influence which bound other queries use.
        let alignment = bounds.axis.get().cross(axis.get()).length_squared();
        (alignment <= 1e-24).then_some(bounds)
    }
}

fn dominant_normal(mesh: &TriMesh) -> Option<Unit3> {
    let mut largest = 0.0;
    let mut direction = None;
    for &[a, b, c] in mesh.triangles() {
        let [a, b, c] = [a, b, c].map(|index| mesh.vertices()[index as usize]);
        let normal = (b - a).cross(c - a);
        let area = normal.abs().max_element();
        if area * 3.0_f64.sqrt() <= largest {
            continue;
        }
        let scaled = normal / area;
        let size = area * scaled.length();
        if size > largest {
            largest = size;
            direction = Unit3::new(scaled);
        }
    }
    direction
}

impl AxialBounds {
    pub(super) fn local_range(&self, placed: &PlacedTool, solid: &Solid) -> [f64; 2] {
        let axis = placed.axis();
        let normal = self.axis.get();
        let (lo, hi, mismatch) = if axis.dot(normal) >= 0.0 {
            (self.min, self.max, axis - normal)
        } else {
            (-self.max, -self.min, axis + normal)
        };
        let pad =
            self.scale * mismatch.abs().element_sum() + solid.roundoff(self.scale(placed.tip()));
        let tip = placed.tip().dot(axis);
        [lo - tip - pad, hi - tip + pad]
    }

    pub(super) fn toward(&self, point: Point3) -> (Unit3, f64) {
        let projection = point.dot(self.axis.get());
        if projection >= self.min.midpoint(self.max) {
            (-self.axis, -self.max)
        } else {
            (self.axis, self.min)
        }
    }

    pub(super) fn scale(&self, point: Point3) -> f64 {
        self.scale.max(point.abs().max_element())
    }

    pub(super) fn nearest(
        &self,
        bvh: &Bvh<'_>,
        point: Point3,
        direction: Unit3,
        plane: f64,
    ) -> Option<(BoundaryPoint, f64)> {
        let gap = plane - point.dot(direction.get());
        let guard = 64.0 * f64::EPSILON * (1.0 + self.scale(point));
        let lower = gap - guard;
        if lower <= 0.0 {
            return None;
        }
        let hit = bvh.ray_cast(point, direction, gap + guard)?;
        // Use a convex combination on the triangle as the witness. The plane
        // bounds the true nearest distance below and the witness bounds it above.
        let [a, b, c] = bvh.mesh().triangle(hit.triangle)?;
        let [u, v, w] = hit.barycentric;
        let point = a * u + b * v + c * w;
        Some((
            BoundaryPoint {
                point,
                face_id: Some(hit.face),
            },
            lower,
        ))
    }
}

#[cfg(test)]
thread_local! {
    static DISABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn pruning_disabled() -> bool {
    DISABLED.get()
}

#[cfg(test)]
pub(super) fn without_pruning<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            DISABLED.set(self.0);
        }
    }
    let _restore = Restore(DISABLED.replace(true));
    run()
}
