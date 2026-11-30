//! Stock-aware geometric engagement for fixed-axis milling, in millimetres.
//! Supply tool-tip chords in a common workpiece frame and query any pose in
//! any order. Results describe the continuously rotating cutting envelope.

mod axial_bands;
pub mod descriptor;
pub mod edge_force;
mod edge_probe;
pub use edge_probe::{EdgeContact, EdgeProbe};
pub mod geometry;
pub mod swept_stock;
use geometry::{ContactProbe, GeometryCatalog, SectorContact, SectorMotion};
use serde::Serialize;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use swept_stock::{BoxStock, StockColumns, SweptStock, height_at_radius, radius_at_height};

pub type Point = [f64; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Flat,
    Ball,
    Bull {
        corner_radius: f64,
    },
    Cone {
        slope: f64,
        tip_radius: f64,
    },
    /// Program-local handle returned by GeometryCatalog::register.
    Registered(usize),
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tool {
    pub radius: f64,
    /// Measured along the tool axis from its lowest tip.
    pub flute_length: f64,
    pub shape: Shape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub from: Point,
    pub to: Point,
    pub dir: i8,
    pub tool: Option<Tool>,
    pub rapid: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub angular_step_deg: f64,
    pub profile_bands: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            angular_step_deg: 2.0,
            profile_bands: 32,
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    Unsupported,
    Uncertain,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Motion {
    Lateral,
    Ramp,
    Plunge,
    Retract,
    Stationary,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ContactSector {
    pub start_deg: f64,
    pub end_deg: f64,
    pub depth_mm: f64,
    pub projected_area_mm2_per_rad: f64,
    pub swept_area_mm2_per_rad: f64,
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Engagement {
    pub status: Status,
    /// Optional sector field for downstream consumers. Angles are relative to
    /// feed in world XY. Omitted sectors have zero cutting contact. On rapids,
    /// rapid_contact separately reports interference with the entire body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sectors: Option<Vec<ContactSector>>,
    pub motion: Motion,
    pub rapid: bool,
    /// Sum of the azimuths with positive engaged flute height.
    pub angle_deg: Option<f64>,
    /// Angular intervals in degrees relative to XY feed, positive CCW in world XY.
    /// Purely axial moves use world +X as zero. A planar end face contributes no arc.
    pub contact_arcs_deg: Vec<[f64; 2]>,
    /// Maximum, over azimuth, of the summed engaged axial intervals.
    pub axial_depth_mm: Option<f64>,
    /// Advancing face/nose contact projected onto XY / nominal disk area.
    pub end_contact_fraction: Option<f64>,
    /// Fresh stock volume per unit commanded tip travel (mm³/mm).
    pub swept_area_mm2: Option<f64>,
    /// Includes sampled overlap of the entire finite cutting body on rapid moves.
    pub rapid_contact: Option<bool>,
}

impl Engagement {
    /// Instantaneous geometric removal rate for a specified actual tip feed.
    pub fn removal_rate_mm3_min(&self, feed_mm_min: f64) -> Option<f64> {
        if self.rapid || !feed_mm_min.is_finite() || feed_mm_min < 0.0 {
            return None;
        }
        self.swept_area_mm2.map(|a| a * feed_mm_min)
    }
}

pub struct EngagementModel<S = BoxStock> {
    stock: SweptStock<S>,
    directions: Vec<[f64; 2]>,
    bands: usize,
}

impl EngagementModel {
    pub fn new(boxes: Vec<Bounds>, moves: Vec<Move>, settings: Settings) -> Result<Self, String> {
        Self::with_geometries(boxes, moves, settings, GeometryCatalog::default())
    }

    pub fn with_geometries(
        boxes: Vec<Bounds>,
        moves: Vec<Move>,
        settings: Settings,
        geometries: GeometryCatalog,
    ) -> Result<Self, String> {
        if boxes.iter().any(|b| {
            !(0..3).all(|i| b.min[i].is_finite() && b.max[i].is_finite() && b.min[i] < b.max[i])
        }) {
            return Err("stock boxes require finite coordinates and positive dimensions".into());
        }
        Self::from_columns_with_geometries(BoxStock::new(boxes), moves, settings, geometries)
    }
}

impl<S: StockColumns> EngagementModel<S> {
    pub fn from_columns(source: S, moves: Vec<Move>, settings: Settings) -> Result<Self, String> {
        Self::from_columns_with_geometries(source, moves, settings, GeometryCatalog::default())
    }

    pub fn from_columns_with_geometries(
        source: S,
        moves: Vec<Move>,
        settings: Settings,
        geometries: GeometryCatalog,
    ) -> Result<Self, String> {
        if !(0.1..=30.0).contains(&settings.angular_step_deg)
            || !(1..=512).contains(&settings.profile_bands)
        {
            return Err("angularStepDeg must be 0.1–30 and profileBands must be 1–512".into());
        }
        for (i, m) in moves.iter().enumerate() {
            if !matches!(m.dir, -1 | 1) || !m.from.iter().chain(&m.to).all(|x| x.is_finite()) {
                return Err(format!(
                    "move {i} requires finite tool-tip coordinates and dir +1 or -1"
                ));
            }
            if let Some(t) = m.tool {
                let profile_ok = match t.shape {
                    Shape::Registered(id) => {
                        let cutter = geometries.get(id).ok_or_else(|| format!("move {i} uses a cutter from a different or missing geometry catalog"))?;
                        cutter.dimensions() == (t.radius, t.flute_length)
                    }
                    Shape::Cone { slope, tip_radius } => {
                        slope > 0.0 && slope.is_finite() && (0.0..=t.radius).contains(&tip_radius)
                    }
                    Shape::Bull { corner_radius } => {
                        corner_radius > 0.0 && corner_radius <= t.radius
                    }
                    _ => true,
                };
                if !profile_ok
                    || ![t.radius, t.flute_length]
                        .iter()
                        .all(|x| x.is_finite() && *x > 0.0)
                {
                    return Err(format!("move {i} has invalid cutter dimensions"));
                }
            }
        }
        // Equal sectors in every quadrant preserve opposite/mirrored feed symmetry.
        let quadrants = (90.0 / settings.angular_step_deg).ceil() as usize;
        let count = 4 * quadrants;
        let directions = (0..count)
            .map(|i| {
                let a = (i as f64 + 0.5) * TAU / count as f64 - PI;
                [a.cos(), a.sin()]
            })
            .collect();
        Ok(Self {
            stock: SweptStock::with_geometries(source, moves, geometries),
            directions,
            bands: settings.profile_bands,
        })
    }

    pub fn stock(&self) -> &SweptStock<S> {
        &self.stock
    }

    pub fn sample(&self, index: usize, fraction: f64) -> Result<Engagement, String> {
        self.evaluate(index, fraction, false)
    }

    pub fn sample_detailed(&self, index: usize, fraction: f64) -> Result<Engagement, String> {
        self.evaluate(index, fraction, true)
    }

    fn evaluate(&self, index: usize, fraction: f64, detailed: bool) -> Result<Engagement, String> {
        let m = self
            .stock
            .moves()
            .get(index)
            .ok_or("move index is outside the program")?;
        if !(0.0..=1.0).contains(&fraction) {
            return Err("fraction must be between 0 and 1".into());
        }
        let delta: Point = std::array::from_fn(|i| m.to[i] - m.from[i]);
        let xy = delta[0].hypot(delta[1]);
        let dz = delta[2] * f64::from(m.dir);
        let distance = xy.hypot(dz);
        let motion = if xy != 0.0 {
            if dz == 0.0 {
                Motion::Lateral
            } else {
                Motion::Ramp
            }
        } else if dz < 0.0 {
            Motion::Plunge
        } else if dz > 0.0 {
            Motion::Retract
        } else {
            Motion::Stationary
        };
        let mut result = Engagement {
            status: Status::Unsupported,
            sectors: None,
            motion,
            rapid: m.rapid,
            angle_deg: None,
            contact_arcs_deg: Vec::new(),
            axial_depth_mm: None,
            end_contact_fraction: None,
            swept_area_mm2: None,
            rapid_contact: None,
        };
        let Some(tool) = m.tool.filter(|t| t.shape != Shape::Unsupported) else {
            return Ok(result);
        };
        let provider = match tool.shape {
            Shape::Registered(id) => self.stock.geometries().get(id),
            _ => None,
        };
        let mut sectors = detailed.then(Vec::new);
        let tip: Point = std::array::from_fn(|i| m.from[i] + fraction * delta[i]);
        let z_end = tip[2] + f64::from(m.dir) * tool.flute_length;
        let bounds = Bounds {
            min: [
                tip[0] - tool.radius,
                tip[1] - tool.radius,
                tip[2].min(z_end),
            ],
            max: [
                tip[0] + tool.radius,
                tip[1] + tool.radius,
                tip[2].max(z_end),
            ],
        };
        let source = self.stock.bounds();
        let in_stock =
            (0..3).all(|i| bounds.max[i] >= source.min[i] && bounds.min[i] <= source.max[i]);
        let mut total = Measures::default();
        let mut collision = false;
        let step = TAU / self.directions.len() as f64;
        let mean_cosine = (step * 0.5).sin() / (step * 0.5);
        if in_stock && !self.stock.already_cleared(index) && (distance > 0.0 || m.rapid) {
            let axis = if xy > 0.0 {
                [delta[0] / xy, delta[1] / xy]
            } else {
                [1.0, 0.0]
            };
            let vz = if distance > 0.0 { dz / distance } else { 0.0 };
            let speed_xy = if distance > 0.0 { xy / distance } else { 0.0 };
            let (frontier, history_fraction) =
                contact_limit(tip, delta, distance, fraction, tool.radius);
            let mut probe = Probe {
                stock: &self.stock,
                index,
                tip: frontier,
                // A nonconvex envelope can shadow its own advancing faces.
                // The analytic convex noses need only the stock at chord start.
                fraction: if provider.is_some() {
                    history_fraction
                } else {
                    0.0
                },
                sign: f64::from(m.dir),
                tool,
                ray: [1.0, 0.0],
                column: Vec::new(),
                error: None,
            };
            let profile = provider.is_none().then(|| Profile::new(tool, self.bands));
            let mut arc_start = None;
            for (i, &[c, s]) in self.directions.iter().enumerate() {
                probe.ray = [axis[0] * c - axis[1] * s, axis[1] * c + axis[0] * s];
                let vr = speed_xy * c;
                let velocity = SectorMotion {
                    radial: vr,
                    axial: vz,
                    mean_cosine,
                    bands: self.bands,
                    rapid: m.rapid,
                };
                let sector = if let Some(geometry) = provider {
                    geometry.contact(&mut probe, velocity)
                } else {
                    probe.analytic_contact(profile.as_ref().unwrap(), velocity)
                };
                if let Some(error) = probe.error.take() {
                    return Err(error);
                }
                if ![
                    sector.depth_mm,
                    sector.swept_area_mm2_per_rad,
                    sector.projected_area_mm2_per_rad,
                ]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.0)
                {
                    return Err(format!(
                        "invalid cutter contact at move {index}, sector {i}"
                    ));
                }
                collision |= m.rapid && sector.body_overlap;
                let degrees = i as f64 * step.to_degrees() - 180.0;
                if let Some(detail) = sectors.as_mut()
                    && (sector.depth_mm > 0.0
                        || sector.projected_area_mm2_per_rad > 0.0
                        || sector.swept_area_mm2_per_rad > 0.0)
                {
                    detail.push(ContactSector {
                        start_deg: degrees,
                        end_deg: (i + 1) as f64 * step.to_degrees() - 180.0,
                        depth_mm: sector.depth_mm,
                        projected_area_mm2_per_rad: sector.projected_area_mm2_per_rad,
                        swept_area_mm2_per_rad: if m.rapid {
                            0.0
                        } else {
                            sector.swept_area_mm2_per_rad
                        },
                    });
                }
                if sector.depth_mm > 0.0 {
                    arc_start.get_or_insert(degrees);
                } else if let Some(start) = arc_start.take() {
                    result.contact_arcs_deg.push([start, degrees]);
                }
                total.depth = total.depth.max(sector.depth_mm);
                total.face += sector.projected_area_mm2_per_rad * step;
                total.swept += sector.swept_area_mm2_per_rad * step;
            }
            if let Some(start) = arc_start {
                result.contact_arcs_deg.push([start, 180.0]);
            }
        }

        // Ignored unknown cuts could only have removed more stock. An air
        // sample in this conservative stock model is consequently still air.
        if (total.swept > 0.0 || collision) && self.stock.has_unknown_before(index, bounds) {
            result.status = Status::Uncertain;
            result.contact_arcs_deg.clear();
            return Ok(result);
        }
        if !total.face.is_finite() || !total.swept.is_finite() {
            return Err(format!(
                "cutter contact integration overflowed at move {index}"
            ));
        }
        result.status = Status::Ok;
        result.sectors = sectors;
        result.angle_deg = Some(
            result
                .contact_arcs_deg
                .iter()
                .fold(0.0, |sum, a| sum + (a[1] - a[0])),
        );
        result.axial_depth_mm = Some(total.depth);
        result.end_contact_fraction =
            Some((total.face / (PI * tool.radius.powi(2))).clamp(0.0, 1.0));
        result.swept_area_mm2 = Some(if m.rapid { 0.0 } else { total.swept });
        result.rapid_contact = m.rapid.then_some(collision);
        Ok(result)
    }
}

/// Use the forward contact limit for a moving tool. At a completed chord,
/// approach its endpoint from inside the commanded path. Keep its own swept
/// prefix just behind the probe in either case (especially on nonconvex tools).
fn contact_limit(
    tip: Point,
    delta: Point,
    distance: f64,
    fraction: f64,
    radius: f64,
) -> (Point, f64) {
    if distance == 0.0 {
        return (tip, fraction);
    }
    let scale = tip.iter().fold(radius.max(1.0), |s, x| s.max(x.abs()));
    let probe_step = (512.0 * f64::EPSILON * scale)
        .max(1e-10 * radius.min(1.0))
        .min(distance / 8.0);
    let (shift, prefix) = if fraction == 1.0 {
        (-2.0 * probe_step, 1.0 - 3.0 * (probe_step / distance))
    } else {
        // A requested point arbitrarily close to the endpoint also remains
        // inside the segment, even if roundoff collapses the displacement.
        (probe_step.min((1.0 - fraction) * distance * 0.5), fraction)
    };
    (
        std::array::from_fn(|i| tip[i] + shift * (delta[i] / distance)),
        prefix,
    )
}

#[derive(Default)]
struct Measures {
    depth: f64,
    face: f64,
    swept: f64,
}

struct Profile {
    land: f64,
    shoulder: f64,
    outer: f64,
    rings: Vec<f64>,
}

impl Profile {
    fn new(tool: Tool, bands: usize) -> Self {
        let land = radius_at_height(tool, 0.0);
        let shoulder = height_at_radius(tool, tool.radius);
        let outer = radius_at_height(tool, tool.flute_length);
        let mut rings = Vec::new();
        if outer > land {
            // Even angle on circular fillets resolves both the flat tip and vertical tangent.
            for i in 0..=bands {
                let t = i as f64 / bands as f64;
                let r = match tool.shape {
                    Shape::Ball | Shape::Bull { .. } => {
                        land + (tool.radius - land) * (t * FRAC_PI_2).sin()
                    }
                    _ => land + (tool.radius - land) * t,
                };
                if r >= outer || i == bands {
                    rings.push(outer);
                    break;
                }
                rings.push(r);
            }
        }
        Self {
            land,
            shoulder,
            outer,
            rings,
        }
    }
}

struct Probe<'a, S> {
    stock: &'a SweptStock<S>,
    index: usize,
    tip: Point,
    fraction: f64,
    sign: f64,
    tool: Tool,
    ray: [f64; 2],
    column: Vec<[f64; 2]>,
    error: Option<String>,
}

impl<S: StockColumns> Probe<'_, S> {
    fn valid_probe(&mut self, radius: f64, bottom: f64, top: f64) -> bool {
        if (0.0..=self.tool.radius).contains(&radius)
            && (0.0..=self.tool.flute_length).contains(&bottom)
            && (bottom..=self.tool.flute_length).contains(&top)
        {
            true
        } else {
            self.error = Some(format!(
                "cutter queried outside its declared envelope at move {}",
                self.index
            ));
            false
        }
    }

    fn analytic_contact(&mut self, profile: &Profile, motion: SectorMotion) -> SectorContact {
        let vr = motion.radial;
        let vz = motion.axial;
        let mut sector = Measures::default();
        if vr > 0.0 && profile.shoulder < self.tool.flute_length {
            sector.depth = self.length(self.tool.radius, profile.shoulder, self.tool.flute_length);
            sector.swept = sector.depth * self.tool.radius * vr * motion.mean_cosine;
        }
        if vz < 0.0 && profile.land > 0.0 {
            let face = self.land_area(profile.land, motion.bands);
            sector.face += face;
            sector.swept += -vz * face;
        }
        if !profile.rings.is_empty() && (vr > 0.0 || vz < 0.0) {
            self.nose(profile, vr, vz, &mut sector);
        }
        SectorContact {
            depth_mm: sector.depth,
            projected_area_mm2_per_rad: sector.face,
            swept_area_mm2_per_rad: sector.swept,
            body_overlap: motion.rapid
                && (sector.swept > 0.0 || self.body_overlap(profile, motion.bands)),
        }
    }

    fn query(&mut self, r: f64, h0: f64, h1: f64) {
        let z0 = self.tip[2] + self.sign * h0;
        let z1 = self.tip[2] + self.sign * h1;
        if let Err(error) = self.stock.try_intervals_into(
            self.tip[0] + self.ray[0] * r,
            self.tip[1] + self.ray[1] * r,
            self.index,
            self.fraction,
            z0.min(z1),
            z0.max(z1),
            &mut self.column,
        ) {
            self.error = Some(error);
        }
    }

    fn length(&mut self, r: f64, h0: f64, h1: f64) -> f64 {
        self.query(r, h0, h1);
        self.resolved_length()
    }

    // Nearly coincident swept faces can leave a one-ulp interval after a
    // round trip through tool and work coordinates. Such an interval cannot
    // establish contact around an otherwise completely cleared circumference.
    fn resolved_length(&self) -> f64 {
        self.column
            .iter()
            .map(|&[lo, hi]| {
                let dz = hi - lo;
                let scale = lo
                    .abs()
                    .max(hi.abs())
                    .max(self.tip[2].abs())
                    .max(self.tool.flute_length);
                if dz > 16.0 * f64::EPSILON * scale {
                    dz
                } else {
                    0.0
                }
            })
            .sum()
    }

    fn surface_in_stock(&mut self, r: f64, h: f64) -> bool {
        // The pose has already advanced beyond its own history. Test a thin
        // slice *inside* the cutting body here: material outside a previously
        // swept tangent surface never constitutes a chip in the current move.
        let z = self.tip[2] + self.sign * h;
        let eps = 64.0
            * f64::EPSILON
            * (1.0 + z.abs() + self.tool.radius + self.tool.flute_length + self.tip[2].abs());
        self.query(r, h, h + eps);
        self.resolved_length() > 0.0
    }

    fn land_area(&mut self, land: f64, bands: usize) -> f64 {
        let unit_area = 0.5 * land * land / bands as f64;
        let count = (0..bands)
            .filter(|i| {
                let r = land * (((*i as f64) + 0.5) / bands as f64).sqrt();
                self.surface_in_stock(r, 0.0)
            })
            .count();
        count as f64 * unit_area
    }

    fn body_overlap(&mut self, profile: &Profile, bands: usize) -> bool {
        // Include the axis and inner limit of the rim. Equal-area midpoint
        // rings alone miss narrow radial interference on axial rapid retracts.
        let rings = (0..bands).map(|i| profile.outer * ((i as f64 + 0.5) / bands as f64).sqrt());
        [0.0, profile.outer * (1.0 - 1e-10)]
            .into_iter()
            .chain(rings)
            .any(|r| self.length(r, height_at_radius(self.tool, r), self.tool.flute_length) > 0.0)
    }

    fn nose(&mut self, profile: &Profile, vr: f64, vz: f64, out: &mut Measures) {
        // A radius engages when radial feed times dh/dr exceeds axial feed.
        // On a round nose the normal rotates monotonically along the fillet.
        let mut first = profile.land;
        let mut last = profile.outer;
        match self.tool.shape {
            Shape::Cone { slope, .. } if vr * slope <= vz => return,
            Shape::Ball | Shape::Bull { .. } if vr * vz > 0.0 => {
                let change =
                    profile.land + (self.tool.radius - profile.land) * vz.abs() / vr.hypot(vz);
                if vr > 0.0 {
                    first = first.max(change);
                } else {
                    last = last.min(change);
                }
            }
            _ => {}
        }
        if first >= last {
            return;
        }
        let mut cuts = Vec::new();
        for ends in profile.rings.windows(2) {
            let lo = ends[0].max(first);
            let hi = ends[1].min(last);
            if lo >= hi {
                continue;
            }
            let h0 = height_at_radius(self.tool, lo);
            let h1 = height_at_radius(self.tool, hi);
            // Split at stock boundaries encountered inside this band. This
            // captures shallow immersions even when thinner than a profile band.
            self.query((lo + hi) * 0.5, h0, h1);
            cuts.clear();
            cuts.push(lo);
            for interval in &self.column {
                for &z in interval {
                    let h = (z - self.tip[2]) * self.sign;
                    if h > h0 && h < h1 {
                        cuts.push(radius_at_height(self.tool, h).clamp(lo, hi));
                    }
                }
            }
            cuts.push(hi);
            cuts.sort_unstable_by(f64::total_cmp);
            for band in cuts.windows(2) {
                let (a, b) = (band[0], band[1]);
                let mid = (a + b) * 0.5;
                if b <= a || !self.surface_in_stock(mid, height_at_radius(self.tool, mid)) {
                    continue;
                }
                let dh = height_at_radius(self.tool, b) - height_at_radius(self.tool, a);
                let projected = (b - a) * (b + a) * 0.5;
                out.depth += dh;
                out.face += projected;
                out.swept += (vr * mid * dh - vz * projected).max(0.0);
            }
        }
    }
}

impl<S: StockColumns> ContactProbe for Probe<'_, S> {
    fn length(&mut self, radius: f64, bottom: f64, top: f64) -> f64 {
        if self.valid_probe(radius, bottom, top) {
            Probe::length(self, radius, bottom, top)
        } else {
            0.0
        }
    }
    fn face(&mut self, radius: f64, height: f64, upward: bool) -> bool {
        if !self.valid_probe(radius, height, height) {
            return false;
        }
        if !upward {
            return self.surface_in_stock(radius, height);
        }
        let z = self.tip[2] + self.sign * height;
        let eps = 64.0
            * f64::EPSILON
            * (1.0 + z.abs() + self.tool.radius + self.tool.flute_length + self.tip[2].abs());
        self.query(radius, height - eps, height);
        self.resolved_length() > 0.0
    }
}
