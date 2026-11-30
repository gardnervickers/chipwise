//! Stock contact at an individual point on a rotating cutting edge.
use crate::swept_stock::{StockColumns, height_at_radius};
use crate::{Bounds, EngagementModel, Move, Point, Shape, Status, Tool, contact_limit};

/// The projection is the local uncut chip thickness divided by feed per tooth,
/// in the first-order, frozen-pose approximation. Unknown history yields an
/// indeterminate status; its projection must not be used for a force decision.
#[derive(Clone, Copy, Debug)]
pub struct EdgeContact {
    pub status: Status,
    pub chip_projection: f64,
}

pub struct EdgeProbe<'a, S> {
    model: &'a EngagementModel<S>,
    index: usize,
    fraction: f64,
    tip: Point,
    velocity: Point,
    tol: f64,
}

impl<S: StockColumns> EngagementModel<S> {
    pub fn edge_probe(&self, index: usize, fraction: f64) -> Result<EdgeProbe<'_, S>, String> {
        let motion = self
            .stock()
            .moves()
            .get(index)
            .ok_or("move index outside the program")?;
        if !(0.0..=1.0).contains(&fraction) {
            return Err("fraction must be between zero and one".into());
        }
        let delta: Point = std::array::from_fn(|i| motion.to[i] - motion.from[i]);
        let len = delta[0].hypot(delta[1]).hypot(delta[2]);
        let tip: Point = std::array::from_fn(|i| motion.from[i] + fraction * delta[i]);
        let velocity = delta.map(|d| if len > 0.0 { d / len } else { 0.0 });
        let scale = tip
            .iter()
            .fold(1.0_f64, |v, p| v.max(p.abs()))
            .max(motion.tool.map_or(0., |t| t.flute_length.max(t.radius)));
        let tol = 32.0 * f64::EPSILON * scale;
        let (tip, fraction) = contact_limit(
            tip,
            delta,
            len,
            fraction,
            motion.tool.map_or(1., |t| t.radius),
        );
        Ok(EdgeProbe {
            model: self,
            index,
            fraction,
            tip,
            velocity,
            tol,
        })
    }
}

impl<S: StockColumns> EdgeProbe<'_, S> {
    fn inside(&self, tool: Tool, r: f64, h: f64) -> Result<bool, String> {
        if r < 0.0 || r > tool.radius || h < 0.0 || h > tool.flute_length {
            return Ok(false);
        }
        if let Shape::Registered(id) = tool.shape {
            let geometry = self
                .model
                .stock()
                .geometries()
                .get(id)
                .expect("validated cutter");
            let pose = Move {
                from: [0.0; 3],
                to: [0.0; 3],
                tool: Some(tool),
                dir: 1,
                rapid: false,
            };
            let mut intervals = Vec::new();
            geometry.swept_column(&pose, 1.0, r, 0.0, &mut intervals);
            if intervals.iter().any(|&[lo, hi]| {
                !(0.0..=tool.flute_length).contains(&lo) || !(lo..=tool.flute_length).contains(&hi)
            }) {
                return Err("geometry returned an invalid static cutter section".into());
            }
            Ok(intervals
                .iter()
                .any(|&[lo, hi]| hi > lo && h >= lo && h <= hi))
        } else {
            Ok(h >= height_at_radius(tool, r))
        }
    }

    /// The station lies on an exposed edge of the declared rotating envelope.
    /// Azimuth is absolute world XY, positive CCW about world +Z. The unit
    /// outward normal is specified in (radial, tool-axis) coordinates, with
    /// the positive tool axis pointing from tip toward spindle. The caller
    /// supplies the cutting edges and their normals independently of the body.
    pub fn contact(
        &self,
        radius: f64,
        height: f64,
        azimuth_rad: f64,
        normal: [f64; 2],
    ) -> Result<EdgeContact, String> {
        if !radius.is_finite()
            || radius < 0.0
            || !height.is_finite()
            || !azimuth_rad.is_finite()
            || !normal.iter().all(|n| n.is_finite())
            || (normal[0].hypot(normal[1]) - 1.0).abs() > 1e-8
        {
            return Err("edge requires a finite position and a unit meridian normal".into());
        }
        let m = &self.model.stock().moves()[self.index];
        let answer = |status, chip_projection| {
            Ok(EdgeContact {
                status,
                chip_projection,
            })
        };
        let Some(tool) = m.tool.filter(|t| t.shape != Shape::Unsupported) else {
            return answer(Status::Unsupported, 0.0);
        };
        let eps = 256.0 * f64::EPSILON * tool.radius.max(tool.flute_length).max(1.0);
        // Probe locally on either side of the indicated meridian surface. At
        // the axis, reflection preserves the radial symmetry of a tip face.
        if !self.inside(
            tool,
            (radius - eps * normal[0]).abs(),
            height - eps * normal[1],
        )? || self.inside(
            tool,
            (radius + eps * normal[0]).abs(),
            height + eps * normal[1],
        )? {
            return Err(
                "edge station does not lie on the declared cutter surface with this outward normal"
                    .into(),
            );
        }
        let (sin, cos) = azimuth_rad.sin_cos();
        let sign = f64::from(m.dir);
        let projection = normal[0] * (cos * self.velocity[0] + sin * self.velocity[1])
            + normal[1] * sign * self.velocity[2];
        if m.rapid
            || self.model.stock().already_cleared(self.index)
            || projection <= 32.0 * f64::EPSILON
        {
            return answer(Status::Ok, 0.0);
        }
        // Evaluate the outward limit of incoming stock. A point on a prior
        // closed sweep, especially at a split chord, can otherwise appear cut
        // merely by the choice of inclusive/exclusive floating-point bounds.
        let x = self.tip[0] + cos * radius;
        let y = self.tip[1] + sin * radius;
        let z = self.tip[2] + sign * height;
        let dz = self.tol * 0.125;
        let mut column = Vec::new();
        self.model.stock().try_intervals_into(
            x,
            y,
            self.index,
            self.fraction,
            z - dz,
            z + dz,
            &mut column,
        )?;
        if column.is_empty() {
            return answer(Status::Ok, 0.0);
        }
        let window = Bounds {
            min: [x - self.tol, y - self.tol, z - dz],
            max: [x + self.tol, y + self.tol, z + dz],
        };
        if self.model.stock().has_unknown_before(self.index, window) {
            return answer(Status::Uncertain, 0.0);
        }
        answer(Status::Ok, projection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Settings,
        geometry::{AxialBand, AxialBands, GeometryCatalog},
    };

    fn block() -> Bounds {
        Bounds {
            min: [-20., -20., -10.],
            max: [20., 20., 10.],
        }
    }
    fn cut(tool: Tool, from: Point, to: Point) -> Move {
        Move {
            from,
            to,
            tool: Some(tool),
            dir: 1,
            rapid: false,
        }
    }

    #[test]
    fn selecting_edge_height_resolves_stacked_cutters_and_preceding_clearance() {
        let mut catalog = GeometryCatalog::default();
        let form = catalog
            .register(
                AxialBands::new(vec![
                    AxialBand {
                        bottom: 0.,
                        top: 1.,
                        radius: 3.,
                    },
                    AxialBand {
                        bottom: 3.,
                        top: 4.,
                        radius: 2.,
                    },
                ])
                .unwrap(),
            )
            .unwrap();
        let lower = Tool {
            shape: Shape::Flat,
            radius: 3.,
            flute_length: 1.,
        };
        let path = vec![
            cut(lower, [-9., 0., 0.], [9., 0., 0.]),
            cut(form, [-9., 0., 0.], [9., 0., 0.]),
        ];
        let model =
            EngagementModel::with_geometries(vec![block()], path, Settings::default(), catalog)
                .unwrap();
        let edge = model.edge_probe(1, 0.5).unwrap();
        assert_eq!(
            edge.contact(3., 0.5, 0., [1., 0.]).unwrap().chip_projection,
            0.
        );
        assert_eq!(
            edge.contact(2., 3.5, 0., [1., 0.]).unwrap().chip_projection,
            1.
        );
        assert!(edge.contact(2., 1.5, 0., [1., 0.]).is_err());
        assert!(edge.contact(2., 3.5, 0., [-1., 0.]).is_err());
    }

    #[test]
    fn unknown_history_masks_an_otherwise_loaded_edge_only() {
        let flat = Tool {
            shape: Shape::Flat,
            radius: 2.,
            flute_length: 2.,
        };
        let unknown = Tool {
            shape: Shape::Unsupported,
            ..flat
        };
        let moves = vec![
            cut(unknown, [-7., 0., 0.], [7., 0., 0.]),
            cut(flat, [-7., 0., 0.], [7., 0., 0.]),
        ];
        let model = EngagementModel::new(vec![block()], moves, Settings::default()).unwrap();
        let edge = model.edge_probe(1, 0.5).unwrap();
        assert_eq!(
            edge.contact(2., 0.5, 0., [1., 0.]).unwrap().status,
            Status::Uncertain
        );
        assert_eq!(
            edge.contact(2., 0.5, std::f64::consts::PI, [1., 0.])
                .unwrap()
                .status,
            Status::Ok
        );
    }
}
