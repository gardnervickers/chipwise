//! A centreline hit alone cannot authorize a groove across a nearby lip,
//! an adjacent protected face, or the back of a thin receiver.

use chipwise_camcore::{
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{
    Bvh, Point3, TriMesh, Unit3,
    removal::{RemovalVolume, RemovalVolumes},
};
use chipwise_ops_prismatic::trace::Engraving;

pub(super) struct OnFaces<'a> {
    pub engraving: Engraving,
    pub mesh: &'a TriMesh,
    pub faces: &'a [u32],
    pub axis: Unit3,
    pub mesh_reserve: f64,
}

impl Pattern for OnFaces<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.engraving.generate(ctx)
    }

    fn authorized_removal(&self, ctx: &PatternCtx<'_>) -> Result<RemovalVolumes, PlanError> {
        let volumes = self.engraving.authorized_removal(ctx)?;
        let bvh = Bvh::new(self.mesh);
        let mut candidates = Vec::new();
        for cell in volumes.cells() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            candidates.clear();
            bvh.triangles_in_aabb(&cell.bounds().expanded(self.mesh_reserve), &mut candidates)
                .map_err(|e| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::InvalidInput,
                        e.to_string(),
                    )
                })?;
            for &i in &candidates {
                let face = self.mesh.face_of()[i as usize].0;
                if self.faces.contains(&face)
                    && self
                        .mesh
                        .triangle_normal(i)
                        .is_some_and(|n| n.get().dot(self.axis.get()) > 1e-12)
                {
                    continue;
                }
                if let Some(witness) = intersection(
                    cell,
                    self.mesh.triangle(i).expect("mesh candidate"),
                    self.mesh_reserve,
                ) {
                    return Err(PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        Some(witness),
                        PlanErrorKind::InvalidInput,
                        format!(
                            "The projected groove reaches face {face} outside the tool-facing receiver. Reduce the depth, use a smaller cutter, or move the guide."
                        ),
                    ));
                }
            }
        }
        Ok(volumes)
    }
}

// Clip the whole triangle, including contacts where all vertices are
// outside. Dropping the optional AABB planes here is conservative.
fn intersection(cell: &RemovalVolume, triangle: [Point3; 3], reserve: f64) -> Option<Point3> {
    let mut polygon = triangle.to_vec();
    let mut clipped = Vec::new();
    for plane in cell.planes() {
        let distance = |p: Point3| (p - plane.at).dot(plane.normal.get()) - reserve - 1e-9;
        let mut a = *polygon.last()?;
        let mut da = distance(a);
        for &b in &polygon {
            let db = distance(b);
            if (da > 0.) != (db > 0.) {
                clipped.push(a.lerp(b, da / (da - db)));
            }
            if db <= 0. {
                clipped.push(b);
            }
            a = b;
            da = db;
        }
        std::mem::swap(&mut polygon, &mut clipped);
        clipped.clear();
    }
    polygon.first().copied()
}
