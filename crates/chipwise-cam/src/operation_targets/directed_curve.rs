/// Ordered samples in one coordinate frame. The resolver sets travel direction
/// and verifies closure; a closed curve repeats its first point at the end.
/// STEP edge IDs and face ownership stay with the source selection.
pub(super) struct DirectedCurve {
    pub(super) points: Vec<[f64; 3]>,
    pub(super) closed: bool,
}

impl DirectedCurve {
    pub(super) fn in_frame(mut self, transform: &impl Fn([f64; 3]) -> [f64; 3]) -> Self {
        for point in &mut self.points {
            *point = transform(*point);
        }
        self
    }

    /// Planar guide strategies require one setup height. Area strategies
    /// instead project the entire curve onto the setup XY plane.
    pub(super) fn planar_profile(&self) -> Result<Vec<[f64; 3]>, String> {
        let z = self.points[0][2];
        if self.points.iter().any(|p| (p[2] - z).abs() > 0.001) {
            return Err("Pick a chain lying at one height in the operation plane.".into());
        }
        Ok(self.points[..self.points.len() - usize::from(self.closed)]
            .iter()
            .map(|p| [p[0], p[1], 0.0])
            .collect())
    }
}
