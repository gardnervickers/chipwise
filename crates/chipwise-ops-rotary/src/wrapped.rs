//! Wrap frames for operations planned on a cylinder chart.
//!
//! A wrap frame is a reference cylinder in the part frame. Chart coordinates
//! are (distance along the axis, arc length at the reference radius), and
//! the tool axis of a wrapped pass is the outward radial direction. Any
//! machine whose admissible orientations include those directions can run
//! the operation. No rotary layout is assumed.

pub mod pocket;

use std::fmt;

use chipwise_camcore::chart::{ChartGeometry, CylinderChart};
use chipwise_geom::{
    FaceId, GeomError, Point2, Point3, Polyline2, SurfaceHint, TriMesh, Unit3,
    plane2d::{Contour2, Region2, Seg2},
};
use chipwise_kinematics::{Admissible, MachineModel, Setup};
use chipwise_tools::RotarySide;

pub use pocket::WrappedPocket;

/// Directions sampled per turn when certifying that a wrap is reachable.
const REACH_SAMPLES_PER_TURN: f64 = 72.0;

/// A wrapped operation's reference cylinder could not be used.
#[derive(Debug)]
pub enum WrapError {
    /// The face has no analytic cylinder to wrap on.
    NotCylindrical(FaceId),
    /// The machine has no table rotary that carries the part.
    NoPartRotary,
    /// The setup or cylinder cannot define a chart.
    Geometry(GeomError),
    /// A radial tool direction on the cylinder is outside the machine's orientations.
    Unreachable {
        /// Radial direction that was requested, in the part frame.
        axis: Unit3,
        /// Angular distance to the nearest admissible direction, in radians.
        error_rad: f64,
    },
    /// An unrolled outline does not form a valid region.
    Region(String),
    /// A point to unroll lies off the reference cylinder.
    OffCylinder {
        /// The offending part-frame point.
        point: Point3,
        /// Its signed radial distance from the reference radius, in millimetres.
        deviation_mm: f64,
    },
}

impl fmt::Display for WrapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotCylindrical(face) => {
                write!(f, "Face {} is not a cylinder to wrap on", face.0)
            }
            Self::NoPartRotary => f.write_str("The machine has no rotary table carrying the part"),
            Self::Geometry(error) => error.fmt(f),
            Self::Region(error) => write!(f, "The unrolled floor outline is not a region: {error}"),
            Self::Unreachable { axis, error_rad } => write!(
                f,
                "The machine cannot hold the tool radial to the wrap cylinder at {:?}. Nearest orientation is {:.3}° away",
                axis.get().to_array(),
                error_rad.to_degrees()
            ),
            Self::OffCylinder {
                point,
                deviation_mm,
            } => write!(
                f,
                "Geometry at {point} is {deviation_mm:.4} mm off the wrap cylinder"
            ),
        }
    }
}

impl std::error::Error for WrapError {}

impl From<GeomError> for WrapError {
    fn from(error: GeomError) -> Self {
        Self::Geometry(error)
    }
}

/// A reference cylinder and its seam in the part frame.
#[derive(Clone, Copy, Debug)]
pub struct WrapFrame {
    chart: CylinderChart,
    origin: Point3,
    axis: Unit3,
    radius: f64,
}

impl WrapFrame {
    /// Wrap on an explicit cylinder. The seam direction sets chart arc zero.
    pub fn on_cylinder(
        origin: Point3,
        axis: Unit3,
        radius: f64,
        seam: Unit3,
    ) -> Result<Self, WrapError> {
        Ok(Self {
            chart: CylinderChart::with_seam(origin, axis, radius, seam)?,
            origin,
            axis,
            radius,
        })
    }

    /// Wrap on an analytic cylindrical face of the part.
    pub fn from_face(part: &TriMesh, face: FaceId, seam: Unit3) -> Result<Self, WrapError> {
        let hint = part
            .faces()
            .iter()
            .find(|info| info.id == face)
            .map(|info| info.hint);
        match hint {
            Some(SurfaceHint::Cylinder {
                axis_point,
                axis,
                radius_mm,
            }) => Self::on_cylinder(axis_point, axis, radius_mm, seam),
            _ => Err(WrapError::NotCylindrical(face)),
        }
    }

    /// Wrap about the rotary table that carries the part, at a radius.
    ///
    /// The cylinder axis is that table's physical axis expressed in the part
    /// frame through the setup, so it stays fixed in the part as the table turns.
    pub fn about_part_rotary(
        machine: &MachineModel,
        setup: &Setup,
        radius: f64,
        seam: Unit3,
    ) -> Result<Self, WrapError> {
        let rotary = machine
            .rotaries()
            .first()
            .filter(|rotary| rotary.side == RotarySide::Table)
            .ok_or(WrapError::NoPartRotary)?;
        let (origin, [x, y, z]) = crate::indexed::mounting(setup);
        let to_part = |v: Point3| x * v.x + y * v.y + z * v.z;
        let axis = Unit3::new(to_part(rotary.direction.get())).ok_or(GeomError::Degenerate {
            what: "rotary axis in the part frame",
            value_mm: 0.0,
        })?;
        let point = origin + to_part(Point3::from_array(rotary.pivot));
        Self::on_cylinder(point, axis, radius, seam)
    }

    /// The planning chart.
    pub fn chart(&self) -> &CylinderChart {
        &self.chart
    }

    /// Reference radius in millimetres.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// The point on the axis where positions along it are zero.
    pub fn origin(&self) -> Point3 {
        self.origin
    }

    /// Cylinder axis direction in the part frame.
    pub fn axis(&self) -> Unit3 {
        self.axis
    }

    /// A part-frame point's position along the axis from the frame's origin
    /// and its distance from the axis, in millimetres.
    pub fn cylindrical(&self, point: Point3) -> (f64, f64) {
        let offset = point - self.origin;
        let along = offset.dot(self.axis.get());
        (along, (offset - self.axis.get() * along).length())
    }

    /// Certify that the machine can hold the tool radial over a chart arc
    /// range, given in continuous arc millimetres at the reference radius.
    ///
    /// Orientation sets of the supported machines are unions of great
    /// circles, bands and points, so a radial family is inside one exactly
    /// when its samples are, up to the angular tolerance.
    pub fn check_reachable(
        &self,
        machine: &MachineModel,
        setup: &Setup,
        arc: std::ops::RangeInclusive<f64>,
        tolerance_rad: f64,
    ) -> Result<(), WrapError> {
        let admissible = Admissible::for_machine(machine, setup);
        let turn = std::f64::consts::TAU * self.radius;
        let span = (arc.end() - arc.start()).clamp(0.0, turn);
        let steps = (span / turn * REACH_SAMPLES_PER_TURN).ceil().max(1.0) as usize;
        for i in 0..=steps {
            let v = arc.start() + span * i as f64 / steps as f64;
            let axis = self.chart.lift(Point2::new(0.0, v), 0.0)?.normal;
            let projection = admissible.project(axis);
            if projection.error_rad > tolerance_rad {
                return Err(WrapError::Unreachable {
                    axis,
                    error_rad: projection.error_rad,
                });
            }
        }
        Ok(())
    }

    /// The pocket region and floor level of a wrapped pocket whose floor is
    /// a coaxial cylindrical face of the part.
    ///
    /// The face's outline is unrolled about this frame's axis. Arc lengths
    /// are measured at the reference radius, so the region is the one a
    /// pocket with radial walls through that outline would have. The floor
    /// level is the face's radius less the reference radius. A face that is
    /// not a coaxial cylinder within `tolerance_mm` is refused.
    ///
    /// A floor that runs all the way around the part, as a groove's does, is
    /// bounded by two loops around the axis. Its region is the turn from
    /// minus to plus half a period, with `around` set.
    pub fn floor_face(
        &self,
        mesh: &TriMesh,
        face: FaceId,
        tolerance_mm: f64,
    ) -> Result<WrappedFloor, WrapError> {
        let ranges = mesh.face_triangle_ranges(face);
        let triangles: Vec<[u32; 3]> = ranges
            .iter()
            .cloned()
            .flatten()
            .filter_map(|index| mesh.triangles().get(index as usize).copied())
            .collect();
        if triangles.is_empty() {
            return Err(WrapError::NotCylindrical(face));
        }
        // Boundary edges are used by one triangle of the face. Key them by
        // position so seams between duplicated vertices still match.
        let key = |index: u32| {
            mesh.vertices()[index as usize]
                .to_array()
                .map(|value| (value * 1e6).round() as i64)
        };
        let mut uses = std::collections::BTreeMap::<([i64; 3], [i64; 3]), (u32, u32, i32)>::new();
        for [a, b, c] in &triangles {
            for (from, to) in [(*a, *b), (*b, *c), (*c, *a)] {
                let (ka, kb) = (key(from), key(to));
                let entry = uses.entry(if ka < kb { (ka, kb) } else { (kb, ka) });
                entry
                    .and_modify(|(_, _, count)| *count += 1)
                    .or_insert((from, to, 1));
            }
        }
        let mut next = std::collections::BTreeMap::<[i64; 3], u32>::new();
        let mut point = std::collections::BTreeMap::<[i64; 3], Point3>::new();
        for &(from, to, count) in uses.values() {
            if count == 1 {
                next.insert(key(from), to);
                point.insert(key(from), mesh.vertices()[from as usize]);
                point.insert(key(to), mesh.vertices()[to as usize]);
            }
        }
        let mut loops = Vec::new();
        while let Some((&start, _)) = next.iter().next() {
            let mut chain = Vec::new();
            let mut at = start;
            while let Some(to) = next.remove(&at) {
                let p = point[&at];
                chain.push(p);
                at = key(to);
                if at == start {
                    break;
                }
            }
            if chain.len() >= 3 {
                loops.push(chain);
            }
        }
        if loops.is_empty() {
            return Err(WrapError::NotCylindrical(face));
        }
        self.floor_loops(&loops, tolerance_mm)
    }

    /// Recover the floor level and continuous chart region from STEP trim loops.
    /// All points must lie on the same cylinder about this machine axis.
    pub fn floor_loops(
        &self,
        loops: &[Vec<Point3>],
        tolerance_mm: f64,
    ) -> Result<WrappedFloor, WrapError> {
        let count: usize = loops.iter().map(Vec::len).sum();
        if count == 0 {
            return Err(WrapError::Region("Select a pocket floor outline.".into()));
        }
        let floor = loops
            .iter()
            .flatten()
            .map(|&point| self.cylindrical(point).1)
            .sum::<f64>()
            / count as f64;
        for &p in loops.iter().flatten() {
            let difference = self.cylindrical(p).1 - floor;
            if !difference.is_finite() || difference.abs() > tolerance_mm {
                return Err(WrapError::OffCylinder {
                    point: p,
                    deviation_mm: difference,
                });
            }
        }
        let (region, around) = self.project_loops(loops)?;
        Ok(WrappedFloor {
            region,
            level: floor - self.radius,
            around,
        })
    }

    /// Project closed trim loops onto this cylinder, unwrapping consecutive
    /// samples locally so a small boundary crossing the seam stays small.
    /// A pair of once-around loops defines an axial band.
    pub fn project_loops(&self, loops: &[Vec<Point3>]) -> Result<(Region2, bool), WrapError> {
        if loops.is_empty() || loops.iter().any(|path| path.len() < 3) {
            return Err(WrapError::Region("Select nonempty closed outlines.".into()));
        }
        let period = std::f64::consts::TAU * self.radius;
        let unrolled: Vec<Vec<Point2>> = loops
            .iter()
            .map(|path| {
                let mut points = Vec::with_capacity(path.len());
                for &point in path {
                    let projected = self.chart.to_chart(point)?;
                    points.push(match points.last() {
                        None => projected,
                        Some(&previous) => self.chart.unwrap_near(projected, previous),
                    });
                }
                Ok::<_, WrapError>(points)
            })
            .collect::<Result<_, _>>()?;
        // Loops that wind around the part bound a floor around it.
        let winding = |points: &[Point2]| {
            let (first, last) = (points[0], points[points.len() - 1]);
            ((last.y - first.y) / period).round()
        };
        let (around, unrolled): (Vec<_>, Vec<_>) = unrolled
            .into_iter()
            .partition(|points| winding(points) != 0.0);
        if !around.is_empty() {
            let region = band(&around, &unrolled, period, winding)?;
            return Ok((region, true));
        }
        // An inner trim can be more than half a turn from the start
        // of a long slot, or from another hole. Use the midpoint of
        // the widest angular interval as the reference. Every contained
        // interval has its midpoint within half a period of that point,
        // even if the operator selected the holes first.
        let extent = |points: &[Point2]| {
            let (lo, hi) = points
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
                    (lo.min(q.y), hi.max(q.y))
                });
            (hi - lo, (lo + hi) * 0.5)
        };
        let (_, reference) = unrolled
            .iter()
            .map(|p| extent(p))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        let mut unrolled: Vec<Vec<Point2>> = unrolled
            .into_iter()
            .map(|points| {
                let shift = ((reference - extent(&points).1) / period).round() * period;
                points
                    .into_iter()
                    .map(|q| Point2::new(q.x, q.y + shift))
                    .collect()
            })
            .collect();
        let (low, high) = unrolled
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), q| {
                (low.min(q.y), high.max(q.y))
            });
        let centre = ((low + high) / 2.0 / period).round() * period;
        for points in &mut unrolled {
            for q in points.iter_mut() {
                q.y -= centre;
            }
        }
        let contours = unrolled
            .iter()
            .map(|points| {
                let segments = (0..points.len())
                    .map(|i| Seg2::Line {
                        from: points[i],
                        to: points[(i + 1) % points.len()],
                    })
                    .filter(|segment| segment.from() != segment.to())
                    .collect();
                Contour2::new(segments, true, 1e-9)
                    .map_err(|error| WrapError::Region(error.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let region = Region2::from_contours(contours, 1e-9)
            .map_err(|error| WrapError::Region(error.to_string()))?;
        Ok((region, false))
    }

    /// Unroll part-frame points on the cylinder into one continuous chart
    /// polyline. Winding is preserved: each point takes the branch nearest
    /// its predecessor, so a path that circles the part keeps every turn.
    ///
    /// Points farther than `tolerance_mm` from the reference radius are
    /// refused instead of being projected.
    pub fn unroll(&self, points: &[Point3], tolerance_mm: f64) -> Result<Polyline2, WrapError> {
        let mut unrolled: Vec<Point2> = Vec::with_capacity(points.len());
        for &point in points {
            let offset = point - self.origin;
            let radial = offset - self.axis.get() * offset.dot(self.axis.get());
            let deviation_mm = radial.length() - self.radius;
            if !deviation_mm.is_finite() || deviation_mm.abs() > tolerance_mm {
                return Err(WrapError::OffCylinder {
                    point,
                    deviation_mm,
                });
            }
            let q = self.chart.to_chart(point)?;
            unrolled.push(match unrolled.last() {
                Some(&previous) => self.chart.unwrap_near(q, previous),
                None => q,
            });
        }
        Ok(Polyline2::new(unrolled)?)
    }
}

/// A wrapped pocket's region and floor level from a picked floor face.
#[derive(Debug, Clone, PartialEq)]
pub struct WrappedFloor {
    /// Pocket region in chart millimetres at the reference radius.
    pub region: Region2,
    /// Floor level, signed from the reference radius.
    pub level: f64,
    /// The region spans one turn and continues around the part.
    pub around: bool,
}

/// The region of one turn, from minus to plus half a period, between two
/// boundary loops that each wind once around the part. Other loops are
/// islands, moved onto that turn.
fn band(
    around: &[Vec<Point2>],
    islands: &[Vec<Point2>],
    period: f64,
    winding: impl Fn(&[Point2]) -> f64,
) -> Result<Region2, WrapError> {
    let refuse = || {
        WrapError::Region(
            "A floor around the part needs two boundary loops that each wind once around it."
                .into(),
        )
    };
    let [first, second] = around else {
        return Err(refuse());
    };
    let start = -0.5 * period;
    // One turn of a winding loop as a chain rising from `start` to `start +
    // period`: the closed loop is unwrapped into a periodic path, cut where
    // it first rises through `start`, and followed for one period.
    let turn = |points: &[Point2]| -> Result<Vec<Point2>, WrapError> {
        let mut points = points.to_vec();
        let turns = winding(&points);
        if turns == -1.0 {
            points.reverse();
        } else if turns != 1.0 {
            return Err(refuse());
        }
        // The loop closes from its last point to its first one turn on.
        let rise = period;
        let m = points.len();
        let base = ((start - points[0].y) / rise).floor() - 1.0;
        let at = |i: usize| {
            let copy = base + (i / m) as f64;
            let q = points[i % m];
            Point2::new(q.x, q.y + copy * rise)
        };
        let cross = (0..3 * m)
            .find(|&i| at(i).y <= start && at(i + 1).y > start)
            .ok_or_else(refuse)?;
        let (a, b) = (at(cross), at(cross + 1));
        let entry = a.lerp(b, (start - a.y) / (b.y - a.y));
        let mut chain = vec![entry];
        chain.extend((cross + 1..=cross + m).map(at));
        chain.push(Point2::new(entry.x, entry.y + period));
        chain.dedup_by(|b, a| a.distance(*b) <= 1e-9);
        Ok(chain)
    };
    let mut outline = turn(first)?;
    outline.extend(turn(second)?.into_iter().rev());
    let contour = |points: &[Point2]| {
        let segments = (0..points.len())
            .map(|i| Seg2::Line {
                from: points[i],
                to: points[(i + 1) % points.len()],
            })
            .filter(|segment| segment.from() != segment.to())
            .collect();
        Contour2::new(segments, true, 1e-9).map_err(|error| WrapError::Region(error.to_string()))
    };
    let mut contours = vec![contour(&outline)?];
    for island in islands {
        let middle = island.iter().map(|q| q.y).sum::<f64>() / island.len() as f64;
        let shift = ((middle - start) / period).floor() * period;
        let moved: Vec<_> = island
            .iter()
            .map(|q| Point2::new(q.x, q.y - shift))
            .collect();
        contours.push(contour(&moved)?);
    }
    Region2::from_contours(contours, 1e-9).map_err(|error| WrapError::Region(error.to_string()))
}

#[cfg(test)]
mod tests;
