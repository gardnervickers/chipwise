//! A fixed-axis cutter built from coaxial cylindrical cutting bands.
//! Each disk cuts on its outer wall and exposed end faces, including the
//! upper face of an undercutting head. Gaps contain no cutting material.

use crate::Move;
use crate::geometry::{ContactProbe, CutterGeometry, SectorContact, SectorMotion};

/// A solid disk from `bottom` to `top` millimetres along the tool axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxialBand {
    pub bottom: f64,
    pub top: f64,
    pub radius: f64,
}

#[derive(Clone, Copy, Debug)]
struct Face {
    inner: f64,
    outer: f64,
    height: f64,
}

#[derive(Clone, Debug)]
pub struct AxialBands {
    bands: Vec<AxialBand>,
    radii: Vec<f64>,
    bottom_faces: Vec<Face>,
    top_faces: Vec<Face>,
}

impl AxialBands {
    /// Bands can be supplied in any order. They may touch at a common height.
    /// At that height only the shoulder beyond the smaller disk is exposed.
    pub fn new(mut bands: Vec<AxialBand>) -> Result<Self, String> {
        if bands.is_empty() {
            return Err("an axial-band cutter requires at least one band".into());
        }
        for b in &bands {
            if !b.bottom.is_finite()
                || !b.top.is_finite()
                || !b.radius.is_finite()
                || b.bottom < 0.0
                || b.top <= b.bottom
                || b.radius <= 0.0
            {
                return Err(
                    "bands require finite heights with 0 <= bottom < top and a positive radius"
                        .into(),
                );
            }
        }
        bands.sort_unstable_by(|a, b| a.bottom.total_cmp(&b.bottom));
        if bands.windows(2).any(|b| b[0].top > b[1].bottom) {
            return Err("cutter bands must not overlap in height".into());
        }
        let mut radii: Vec<_> = bands.iter().map(|band| band.radius).collect();
        radii.sort_unstable_by(f64::total_cmp);
        radii.dedup();
        let mut bottom_faces = Vec::new();
        let mut top_faces = Vec::new();
        for (i, b) in bands.iter().enumerate() {
            let below = i.checked_sub(1).and_then(|index| bands.get(index));
            let bottom_inner = below
                .filter(|a| a.top == b.bottom)
                .map_or(0.0, |a| a.radius);
            let top_inner = bands
                .get(i + 1)
                .filter(|a| a.bottom == b.top)
                .map_or(0.0, |a| a.radius);
            if bottom_inner < b.radius {
                bottom_faces.push(Face {
                    inner: bottom_inner,
                    outer: b.radius,
                    height: b.bottom,
                });
            }
            if top_inner < b.radius {
                top_faces.push(Face {
                    inner: top_inner,
                    outer: b.radius,
                    height: b.top,
                });
            }
        }
        Ok(Self {
            bands,
            radii,
            bottom_faces,
            top_faces,
        })
    }

    fn overlaps(&self, probe: &mut dyn ContactProbe, r: f64) -> bool {
        self.bands
            .iter()
            .any(|b| r <= b.radius && probe.length(r, b.bottom, b.top) > 0.0)
    }
}

impl CutterGeometry for AxialBands {
    fn dimensions(&self) -> (f64, f64) {
        (*self.radii.last().unwrap(), self.bands.last().unwrap().top)
    }

    fn swept_column(&self, motion: &Move, fraction: f64, x: f64, y: f64, out: &mut Vec<[f64; 2]>) {
        let start = out.len();
        let [sx, sy, sz] = motion.from;
        let dx = motion.to[0] - sx;
        let dy = motion.to[1] - sy;
        let dz = motion.to[2] - sz;
        let length = dx.hypot(dy);
        let (px, py) = (x - sx, y - sy);
        let (along, across) = if length > 0.0 {
            let (ux, uy) = (dx / length, dy / length);
            (px * ux + py * uy, (px * uy - py * ux).abs())
        } else {
            (0.0, px.hypot(py))
        };
        for b in &self.bands {
            if across > b.radius {
                continue;
            }
            let (entry, exit) = if length > 0.0 {
                let half = ((b.radius - across) * (b.radius + across)).sqrt();
                let entry = ((along - half) / length).max(0.0);
                let exit = ((along + half) / length).min(fraction);
                if entry > exit {
                    continue;
                }
                (entry, exit)
            } else {
                (0.0, fraction)
            };
            let z1 = sz + dz * entry;
            let z2 = sz + dz * exit;
            let (bottom, top) = if motion.dir > 0 {
                (b.bottom, b.top)
            } else {
                (-b.top, -b.bottom)
            };
            out.push([z1.min(z2) + bottom, z1.max(z2) + top]);
        }
        // A ramp can carry one band's disk into another band's swept volume.
        let intervals = &mut out[start..];
        intervals.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
        let mut n = 0;
        for i in 0..intervals.len() {
            let interval = intervals[i];
            if n > 0 && interval[0] <= intervals[n - 1][1] {
                intervals[n - 1][1] = intervals[n - 1][1].max(interval[1]);
            } else {
                intervals[n] = interval;
                n += 1;
            }
        }
        out.truncate(start + n);
    }

    fn contact(&self, probe: &mut dyn ContactProbe, motion: SectorMotion) -> SectorContact {
        let mut contact = SectorContact::default();
        if motion.radial > 0.0 {
            for b in &self.bands {
                let depth = probe.length(b.radius, b.bottom, b.top);
                contact.depth_mm += depth;
                contact.swept_area_mm2_per_rad +=
                    depth * b.radius * motion.radial * motion.mean_cosine;
            }
        }
        if motion.axial == 0.0 && !motion.rapid {
            return contact;
        }
        if motion.rapid {
            contact.body_overlap = contact.depth_mm > 0.0
                || self.overlaps(probe, 0.0)
                || self
                    .radii
                    .iter()
                    .any(|r| self.overlaps(probe, r * (1.0 - 1e-10)));
        }
        let upward = motion.axial > 0.0;
        let faces = if upward {
            &self.top_faces
        } else {
            &self.bottom_faces
        };
        let max_radius = self.dimensions().0;
        let mut inner = 0.0;
        for &outer in &self.radii {
            // Split at every shoulder radius. All faces use the same equal-area
            // samples so their projected footprints can be unioned without
            // losing the separate removal at simultaneous cutting levels.
            let ring_area = (outer - inner) * (outer + inner) * 0.5;
            let area_fraction = 2.0 * ring_area / (max_radius * max_radius);
            let n = (motion.bands as f64 * area_fraction).ceil().max(1.0) as usize;
            let unit_area = ring_area / n as f64;
            for j in 0..n {
                let r = (inner * inner + 2.0 * unit_area * (j as f64 + 0.5)).sqrt();
                if motion.axial != 0.0 {
                    let contacts = faces
                        .iter()
                        .filter(|f| r > f.inner && r < f.outer && probe.face(r, f.height, upward))
                        .count();
                    if contacts > 0 {
                        contact.projected_area_mm2_per_rad += unit_area;
                        contact.swept_area_mm2_per_rad +=
                            contacts as f64 * unit_area * motion.axial.abs();
                        if motion.rapid {
                            contact.body_overlap = true;
                        }
                    }
                }
                if motion.rapid && !contact.body_overlap {
                    contact.body_overlap = self.overlaps(probe, r);
                }
            }
            inner = outer;
        }
        contact
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(bottom: f64, top: f64, radius: f64) -> AxialBand {
        AxialBand {
            bottom,
            top,
            radius,
        }
    }

    fn chord(from: [f64; 3], to: [f64; 3], dir: i8) -> Move {
        Move {
            from,
            to,
            dir,
            tool: None,
            rapid: false,
        }
    }

    // A solid stack of stock from low to high in local tool-axis coordinates.
    struct Slab(f64, f64);

    impl ContactProbe for Slab {
        fn length(&mut self, _r: f64, bottom: f64, top: f64) -> f64 {
            (top.min(self.1) - bottom.max(self.0)).max(0.0)
        }
        fn face(&mut self, _r: f64, height: f64, upward: bool) -> bool {
            if upward {
                self.0 <= height && height < self.1
            } else {
                self.0 < height && height <= self.1
            }
        }
    }

    fn axial(v: f64) -> SectorMotion {
        SectorMotion {
            radial: 0.0,
            axial: v,
            mean_cosine: 1.0,
            bands: 32,
            rapid: false,
        }
    }

    #[test]
    fn validates_bands_and_orders_them_axially() {
        assert!(AxialBands::new(vec![]).is_err());
        for bad in [
            band(-1.0, 1.0, 1.0),
            band(1.0, 1.0, 1.0),
            band(2.0, 1.0, 1.0),
            band(0.0, 1.0, 0.0),
            band(0.0, f64::INFINITY, 1.0),
            band(0.0, 1.0, f64::NAN),
        ] {
            assert!(AxialBands::new(vec![bad]).is_err());
        }
        assert!(AxialBands::new(vec![band(1.0, 2.0, 1.0), band(0.0, 1.5, 2.0)]).is_err());
        let tool = AxialBands::new(vec![band(4.0, 5.0, 2.0), band(1.0, 3.0, 4.0)]).unwrap();
        assert_eq!(tool.dimensions(), (4.0, 5.0));
    }

    #[test]
    fn ramp_sweeps_each_finite_band_to_its_own_radius_in_both_setups() {
        let tool = AxialBands::new(vec![band(0.0, 1.0, 1.0), band(4.0, 5.0, 2.0)]).unwrap();
        let mut out = vec![[-50.0, -40.0]];
        let travel = chord([-4.0, 0.0, 0.0], [4.0, 0.0, -4.0], 1);
        tool.swept_column(&travel, 0.5, 0.0, 0.0, &mut out);
        assert_eq!(out, [[-50.0, -40.0], [-2.0, -0.5], [2.0, 4.0]]);
        out.clear();
        tool.swept_column(&Move { dir: -1, ..travel }, 0.5, 0.0, 0.0, &mut out);
        assert_eq!(out, [[-7.0, -5.0], [-3.0, -1.5]]);
        out.clear();
        tool.swept_column(&travel, 0.2, 0.0, 0.0, &mut out);
        assert!(out.is_empty());

        let plunge = chord([0.0, 0.0, 0.0], [0.0, 0.0, -5.0], 1);
        tool.swept_column(&plunge, 1.0, 0.5, 0.0, &mut out);
        assert_eq!(out, [[-5.0, 5.0]]);
        out.clear();
        tool.swept_column(&plunge, 1.0, 1.5, 0.0, &mut out);
        assert_eq!(out, [[-1.0, 5.0]]);
    }

    #[test]
    fn undercutting_retract_exposes_only_the_upper_annular_shoulder() {
        // A narrow neck is contiguous with a large cutting head. The shelf
        // begins immediately above the head, below the top of the neck.
        for neck in [2.0, 3.999] {
            let tool = AxialBands::new(vec![band(0.0, 1.0, 4.0), band(1.0, 3.0, neck)]).unwrap();
            let mut shelf = Slab(1.0, 1.1);
            let sample = tool.contact(
                &mut shelf,
                SectorMotion {
                    bands: 1,
                    ..axial(1.0)
                },
            );
            let annulus = 0.5 * (4.0 - neck) * (4.0 + neck);
            assert!((sample.projected_area_mm2_per_rad - annulus).abs() < 1e-12);
            assert!((sample.swept_area_mm2_per_rad - annulus).abs() < 1e-12);
            assert_eq!(sample.depth_mm, 0.0);
            assert_eq!(
                tool.contact(&mut shelf, axial(-1.0)).swept_area_mm2_per_rad,
                0.0
            );
        }
    }

    #[test]
    fn simultaneous_faces_sum_removal_but_union_their_projected_areas() {
        let tool = AxialBands::new(vec![band(0.0, 1.0, 3.0), band(4.0, 5.0, 2.0)]).unwrap();
        for direction in [-1.0, 1.0] {
            let sample = tool.contact(&mut Slab(-1.0, 6.0), axial(direction));
            assert!((sample.projected_area_mm2_per_rad - 4.5).abs() < 1e-12);
            assert!((sample.swept_area_mm2_per_rad - 6.5).abs() < 1e-12);
        }
        let gap = tool.contact(
            &mut Slab(2.0, 3.0),
            SectorMotion {
                rapid: true,
                ..axial(1.0)
            },
        );
        assert!(!gap.body_overlap);
        assert_eq!(gap.swept_area_mm2_per_rad, 0.0);
        let side = tool.contact(
            &mut Slab(-1.0, 6.0),
            SectorMotion {
                radial: 1.0,
                ..axial(0.0)
            },
        );
        assert_eq!(side.depth_mm, 2.0);
        assert_eq!(side.swept_area_mm2_per_rad, 5.0);
    }

    #[test]
    fn a_retracting_lower_band_enters_the_shadow_swept_by_its_upper_band() {
        use crate::{Bounds, EngagementModel, Motion, Settings, geometry::GeometryCatalog};
        use std::f64::consts::PI;

        for dir in [1, -1] {
            let geometry = AxialBands::new(vec![band(0.0, 1.0, 3.0), band(4.0, 5.0, 2.0)]).unwrap();
            let mut catalog = GeometryCatalog::default();
            let handle = catalog.register(geometry).unwrap();
            let travel = Move {
                tool: Some(handle),
                ..chord([0.0; 3], [0.0, 0.0, 8.0 * f64::from(dir)], dir)
            };
            let solid = Bounds {
                min: [-20.0; 3],
                max: [20.0; 3],
            };
            let model = EngagementModel::with_geometries(
                vec![solid],
                vec![travel],
                Settings::default(),
                catalog,
            )
            .unwrap();
            for (distance, area) in [(1.0, 13.0 * PI), (5.0, 9.0 * PI)] {
                let reading = model.sample(0, distance / 8.0).unwrap();
                assert_eq!(reading.motion, Motion::Retract);
                assert_eq!(reading.axial_depth_mm, Some(0.0));
                assert!((reading.end_contact_fraction.unwrap() - 1.0).abs() < 1e-10);
                assert!((reading.swept_area_mm2.unwrap() - area).abs() < 1e-8);
            }
        }
    }
}
