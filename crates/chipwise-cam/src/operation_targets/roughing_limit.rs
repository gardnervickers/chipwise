use chipwise_geom::{Point3, Vec3};
use serde::Deserialize;

use crate::Part;

/// Model-space geometry of a selected limit. A face must project edge-on.
pub(crate) enum RoughingLimit {
    Plane { point: Point3, normal: Vec3 },
    Line { point: Point3, along: Vec3 },
}

impl Part {
    pub(crate) fn roughing_limit(&self, pick: &str) -> Result<RoughingLimit, String> {
        if let Some(index) = pick
            .strip_prefix("face-")
            .and_then(|id| id.parse::<usize>().ok())
        {
            let face = &self.analysis["faces"][index];
            if face["kind"] != "plane"
                || self
                    .model
                    .as_ref()
                    .is_some_and(|model| !model.machinable_face(index))
            {
                return Err("A picked limit must be a planar model face.".into());
            }
            let vector = |key: &str| {
                <[f64; 3]>::deserialize(&face[key])
                    .map(Point3::from_array)
                    .map_err(|_| "The picked face has no resolved plane.".to_owned())
            };
            return Ok(RoughingLimit::Plane {
                point: vector("centroid")?,
                normal: vector("direction")?,
            });
        }
        let index = pick
            .strip_prefix("edge-")
            .and_then(|id| id.parse::<usize>().ok())
            .ok_or("A picked limit has an invalid model reference.")?;
        if self
            .model
            .as_ref()
            .is_some_and(|model| model.edge_reference(index).is_none())
        {
            return Err("A picked limit edge is no longer in the model.".into());
        }
        let (chain, points) = self.native_edge_curve(pick)?;
        if self.model.is_some() {
            let [point, end] = crate::region::Source::new(self)?
                .route(&chain, None)?
                .straight_edge()?;
            if chain.closed || end.distance(point) <= 1e-6 {
                return Err("A picked limit requires a straight edge.".into());
            }
            return Ok(RoughingLimit::Line {
                point,
                along: (end - point).normalize(),
            });
        }
        let point = Point3::from_array(points[0]);
        let last = Point3::from_array(points[points.len() - 1]);
        let chord = last - point;
        let length = chord.length();
        if chain.closed || length <= 1e-6 {
            return Err("A picked limit requires a straight edge.".into());
        }
        let along = chord / length;
        // STEP edge samples keep four decimal places. Test the model edge
        // before projecting, so a curved edge seen edge-on cannot pass.
        if points
            .into_iter()
            .any(|p| (Point3::from_array(p) - point).cross(along).length() > 0.0002)
        {
            return Err("A picked limit requires a straight edge.".into());
        }
        Ok(RoughingLimit::Line { point, along })
    }
}
