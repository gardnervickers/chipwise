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
    /// Two consecutive points leave both rotation senses possible.
    AmbiguousTurn,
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
            Self::AmbiguousTurn => write!(
                f,
                "An exact half-turn needs an intermediate point to establish the boundary direction."
            ),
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

    /// Each physical sample advances along the nearest angular branch.
    /// A half-turn has no distinguished nearest continuation.
    fn advance(&self, point: Point2, previous: Point2) -> Result<Point2, WrapError> {
        let next = self.chart.unwrap_near(point, previous);
        let delta = (next.y - previous.y).abs();
        let half = std::f64::consts::PI * self.radius;
        if (delta - half).abs() <= 64. * f64::EPSILON * half {
            return Err(WrapError::AmbiguousTurn);
        }
        Ok(next)
    }

    fn lifted_loop(&self, path: &[Point3]) -> Result<Vec<Point2>, WrapError> {
        if path.len() < 3 {
            return Err(WrapError::Region("Select nonempty closed outlines.".into()));
        }
        let mut points = Vec::with_capacity(path.len());
        for &point in path {
            let projected = self.chart.to_chart(point)?;
            points.push(match points.last() {
                None => projected,
                Some(&previous) => self.advance(projected, previous)?,
            });
        }
        // Permit implicit closure, but check its sense too.
        if path.first() != path.last() {
            self.advance(points[0], *points.last().unwrap())?;
        }
        Ok(points)
    }

    /// On a verified full-turn band, the two winding paths are its rims.
    /// A contractible trim stays an interior even if a chart cut divides it.
    pub fn winds(&self, path: &[Point3]) -> Result<bool, WrapError> {
        let points = self.lifted_loop(path)?;
        Ok(winding(&points, std::f64::consts::TAU * self.radius) != 0.)
    }

    /// Project closed trim loops onto this cylinder, unwrapping consecutive
    /// samples locally so a small boundary crossing the seam stays small.
    /// A pair of once-around loops defines an axial band.
    pub fn project_loops(&self, loops: &[Vec<Point3>]) -> Result<(Region2, bool), WrapError> {
        if loops.is_empty() {
            return Err(WrapError::Region("Select nonempty closed outlines.".into()));
        }
        let period = std::f64::consts::TAU * self.radius;
        let unrolled: Vec<_> = loops
            .iter()
            .map(|path| self.lifted_loop(path))
            .collect::<Result<_, _>>()?;
        let (around, unrolled): (Vec<_>, Vec<_>) = unrolled
            .into_iter()
            .partition(|points| winding(points, period) != 0.0);
        if !around.is_empty() {
            let region = band(&around, &unrolled, period)?;
            return Ok((region, true));
        }
        // An inner trim can be more than half a turn from the start
        // of a long slot, or from another hole. Use the midpoint of
        // the widest angular interval as the reference. Every contained
        // interval has its midpoint within half a period of that point,
        // even if the operator selected the holes first.
        let extent = |points: &[Point2]| {
            let (lo, hi) = arc_extent(points);
            (hi - lo, lo.midpoint(hi))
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
                Some(&previous) => self.advance(q, previous)?,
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

fn winding(points: &[Point2], period: f64) -> f64 {
    ((points[points.len() - 1].y - points[0].y) / period).round()
}

/// Prefer a free gap in all angular projections. Otherwise split across
/// physical interiors and rejoin them after periodic replication.
fn band_cut(rims: &[Vec<Point2>], islands: &[Vec<Point2>], period: f64) -> Result<f64, WrapError> {
    let start = -0.5 * period;
    let mut blocked = Vec::new();
    for points in islands {
        let (lo, hi) = arc_extent(points);
        let left = (lo - start).rem_euclid(period);
        let right = left + (hi - lo);
        blocked.push((left, right.min(period)));
        if right >= period {
            blocked.push((0., right - period));
        }
    }
    let margin = 1e-9;
    // A partial shared seam can leave an axial step along either
    // winding rim. A chart cut through that step backtracks.
    for step in rims.iter().flat_map(|rim| rim.windows(2)) {
        if (step[1].y - step[0].y).abs() <= margin && (step[1].x - step[0].x).abs() > margin {
            let s = (step[0].y - start).rem_euclid(period);
            blocked.push((s, s));
        }
    }
    if blocked
        .iter()
        .all(|&(a, b)| a > margin && b < period - margin)
    {
        return Ok(start);
    }
    blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best = (0., 0.);
    let mut end = 0.;
    for (left, right) in blocked.into_iter().chain([(period, period)]) {
        if left - end > best.0 {
            best = (left - end, 0.5 * (left + end));
        }
        end = f64::max(end, right);
    }
    if best.0 <= 2. * margin {
        // A cut through a port is fine. Keep it transverse by working
        // between vertices, away from axial steps and tangent contacts.
        let mut stops = vec![0., period];
        stops.extend(
            rims.iter()
                .chain(islands)
                .flatten()
                .map(|q| (q.y - start).rem_euclid(period)),
        );
        stops.sort_by(f64::total_cmp);
        for span in stops.windows(2) {
            if span[1] - span[0] > best.0 {
                best = (span[1] - span[0], span[0].midpoint(span[1]));
            }
        }
        if best.0 <= 2. * margin {
            return Err(WrapError::Region(
                "Cannot resolve a transverse cut through the winding band.".into(),
            ));
        }
    }
    Ok(start + best.1)
}

fn arc_extent(points: &[Point2]) -> (f64, f64) {
    points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| {
            (a.min(q.y), b.max(q.y))
        })
}

/// One continuous turn between two winding rims. Every other loop must be
/// interior to this same band.
fn band(
    around: &[Vec<Point2>],
    islands: &[Vec<Point2>],
    period: f64,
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
    let start = band_cut(around, islands, period)?;
    // One turn of a winding loop as a chain rising from `start` to `start +
    // period`: the closed loop is unwrapped into a periodic path, cut where
    // it first rises through `start`, and followed for one period.
    let turn = |points: &[Point2]| -> Result<Vec<Point2>, WrapError> {
        let mut points = points.to_vec();
        let turns = winding(&points, period);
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
    let rims = [turn(first)?, turn(second)?];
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
    // Give every physical opening whose translates intersect this turn a
    // *whole* contour. Validate those against one longer strip before
    // trimming to a turn. A hole split by the cut cannot become an island
    // by parity or escape overlap checks against a neighbour on another turn.
    let mut contours = Vec::new();
    let mut flank = 0;
    for island in islands {
        let (low, high) = arc_extent(island);
        let shift = ((low - start) / period).floor() * period;
        let preceding = ((high - shift - start) / period).floor();
        if !preceding.is_finite() || preceding > f64::from(pocket::MAX_WINDING_TURNS) {
            return Err(WrapError::Region(
                "Interior trim exceeds the supported turn count.".into(),
            ));
        }
        let preceding = preceding as i32;
        flank = flank.max(preceding);
        for n in 0..=preceding {
            let offset = shift + f64::from(n) * period;
            let moved: Vec<_> = island
                .iter()
                .map(|q| Point2::new(q.x, q.y - offset))
                .collect();
            contours.push(contour(&moved)?);
        }
    }
    let mut outline = Vec::new();
    for (i, rim) in rims.iter().enumerate() {
        let at = outline.len();
        for n in -flank..=flank {
            for q in &rim[..rim.len() - 1] {
                outline.push(Point2::new(q.x, q.y + f64::from(n) * period));
            }
        }
        outline.push(Point2::new(rim[0].x, start + f64::from(flank + 1) * period));
        if i == 1 {
            outline[at..].reverse();
        }
    }
    let interiors = contours.len();
    contours.insert(0, contour(&outline)?);
    let region = Region2::from_contours(contours, 1e-9)
        .map_err(|error| WrapError::Region(error.to_string()))?;
    if region.components().len() != 1 || region.components()[0].holes.len() != interiors {
        return Err(WrapError::Region(
            "Each interior trim must lie within the winding rims.".into(),
        ));
    }
    if flank == 0 {
        return Ok(region);
    }
    let bounds = region.bounds();
    let fail = |e: chipwise_geom::plane2d::Plane2dError| WrapError::Region(e.to_string());
    let window = Region2::rectangle(
        Point2::new(bounds.min.x - 1., start),
        Point2::new(bounds.max.x + 1., start + period),
    )
    .map_err(fail)?;
    Ok(region
        .boolean(
            &window,
            chipwise_geom::BooleanOp::Intersection,
            chipwise_geom::OffsetOptions { tolerance_mm: 1e-7 },
        )
        .map_err(fail)?
        .region)
}

#[cfg(test)]
mod tests;
