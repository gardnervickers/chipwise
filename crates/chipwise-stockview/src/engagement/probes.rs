//! Independent ring samples and dependent angle refinement probes.

use chipwise_geom::Point3;

pub(super) struct Probes<Point, Batch> {
    pub(super) point: Point,
    pub(super) batch: Option<Batch>,
}

impl<Point, Batch> Probes<Point, Batch> {
    pub(super) fn new(point: Point, batch: Batch) -> Self {
        Self {
            point,
            batch: Some(batch),
        }
    }
}

#[cfg(test)]
impl<Point> Probes<Point, fn(&[Point3], &mut [bool])> {
    pub(super) fn scalar(point: Point) -> Self {
        Self { point, batch: None }
    }
}

pub(super) fn sampled_angles(
    masks: &mut [u64],
    angles: &[(f64, f64, f64)],
    sample: impl Fn(f64, f64) -> Option<Point3>,
    batch: &impl Fn(&[Point3], &mut [bool]),
) {
    let mut points = [Point3::ZERO; 64];
    let mut indices = [0_u8; 64];
    let mut inside = [false; 64];
    for (angles, mask) in angles.chunks(64).zip(masks) {
        let mut count = 0;
        for (i, &(_, sin, cos)) in angles.iter().enumerate() {
            if let Some(point) = sample(sin, cos) {
                points[count] = point;
                indices[count] = i as u8;
                count += 1;
            }
        }
        let inside = &mut inside[..count];
        batch(&points[..count], inside);
        *mask = 0;
        for (&i, &mut present) in indices.iter().zip(inside) {
            *mask |= u64::from(present) << i;
        }
    }
}
