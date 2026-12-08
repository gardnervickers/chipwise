//! Inter-pass crest sampling on parallel cut passes and named surface patches.
//!
//! The chart supplies an outward viewing direction and transect stations.
//! The cut direction and inter-pass intervals come from the actual path.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_geom::{
    Bvh, FaceId, Part, Point2, Point3, PointIn, Rigid, Unit3, UnitIn, Vec3, sample_surface,
};
use chipwise_sim::verdict::Simulation;
use chipwise_toolpath::{MoveKind, Span};
use serde::{Deserialize, Serialize};

use crate::{Case, Error};

/// Expected height model for crest comparisons.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CuspTarget {
    /// Report measured crests without an analytic height requirement.
    Unspecified,
    /// Upper bound for measured crests on a non-analytic surface.
    AtMost {
        /// Maximum signed crest height in mm, before the grid allowance.
        max_height_mm: f64,
    },
    /// Closed-form crest for parallel ball-finishing passes on a plane.
    FlatBall {
        /// Ball nose radius in mm.
        radius_mm: f64,
        /// Intended stepover in mm, independent of the measured path.
        stepover_mm: f64,
    },
    /// Crest against an independently supplied spherical surface and ball paths.
    SphereBall {
        /// Part-frame sphere center.
        center_mm: Point3,
        /// Part radius in mm.
        surface_radius_mm: f64,
        /// Ball nose radius in mm.
        ball_radius_mm: f64,
        /// Independent reference passes, each a ball-center polyline in mm.
        centers_mm: Vec<Vec<Point3>>,
    },
}

impl CuspTarget {
    /// Whether a missing numeric crest target should fail the height gate.
    pub fn requires_height_check(&self) -> bool {
        !matches!(self, Self::Unspecified)
    }

    fn height(&self, point: Point3, chart_axis: Unit3) -> Option<f64> {
        match self {
            Self::Unspecified | Self::AtMost { .. } => None,
            Self::FlatBall {
                radius_mm,
                stepover_mm,
            } => Some(radius_mm - (radius_mm.powi(2) - (stepover_mm / 2.0).powi(2)).sqrt()),
            Self::SphereBall {
                center_mm,
                surface_radius_mm,
                ball_radius_mm,
                centers_mm,
            } => {
                let n = chart_axis.get();
                let from_center = point - center_mm;
                let cross = from_center - n * from_center.dot(n);
                let depth = (surface_radius_mm.powi(2) - cross.length_squared()).sqrt();
                let normal = Unit3::new(cross + n * depth)?;
                let surface = center_mm + normal.get() * *surface_radius_mm;
                ball_envelope_height(surface, normal, *ball_radius_mm, centers_mm)
            }
        }
    }
}

/// One parallel-pass crest check, scoped to a named, single-valued surface patch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuspSpec {
    /// Stable operation id.
    pub operation: String,
    /// Named face set in the case.
    pub face_set: String,
    /// Chart origin in part-frame mm.
    pub origin_mm: Point3,
    /// Expected sign of the cut direction, projected onto the chart.
    pub along_hint: Unit3,
    /// Outward view direction. The face patch must be single-valued from here.
    pub chart_axis: Unit3,
    /// Distance in mm along the inferred cut direction for each transect.
    pub stations_mm: Vec<f64>,
    /// Largest allowed contact-to-contact gap across a transect in mm.
    pub max_gap_mm: f64,
    /// Cross-pass distance in chart mm within which a probe is covered.
    pub reach_mm: f64,
    /// Signed depth searched in each direction from the nominal surface.
    pub probe_mm: f64,
    /// Minimum area-weighted fraction of the named mesh face set reached by a pass.
    pub min_coverage: f64,
    /// Multiplier on simulation spacing in the crest height band.
    pub spacing_factor: f64,
    /// Expected crest model.
    pub target: CuspTarget,
}

impl CuspSpec {
    /// Carries the chart and independent reference geometry through an L7 transform.
    pub fn transformed(&self, rigid: &Rigid<Part, Part>) -> Self {
        let point = |p| rigid.apply_point(PointIn::new(p)).into_inner();
        let unit = |u| rigid.apply_unit(UnitIn::new(u)).into_inner();
        let mut spec = self.clone();
        spec.origin_mm = point(self.origin_mm);
        spec.along_hint = unit(self.along_hint);
        spec.chart_axis = unit(self.chart_axis);
        if let CuspTarget::SphereBall {
            center_mm,
            centers_mm,
            ..
        } = &mut spec.target
        {
            *center_mm = point(*center_mm);
            for pass in centers_mm {
                for center in pass {
                    *center = point(*center);
                }
            }
        }
        spec
    }
}

/// Largest signed normal thickness between two adjacent contact lines.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Crest {
    /// Transect's index in the specification.
    pub transect: usize,
    /// Across-pass interval in chart millimetres.
    pub interval_mm: [f64; 2],
    /// Measured signed height in mm.
    pub height_mm: f64,
    /// Expected height in mm, if available.
    pub target_mm: Option<f64>,
    /// Part-frame nominal surface point at the measured crest.
    pub point_mm: Point3,
    /// Span of the bounding cut nearest to the measured crest.
    pub span: usize,
    /// Move or arriving sample in that span.
    pub item: usize,
}

/// Crest statistics for a named face set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CuspMetrics {
    /// One measured local maximum per usable adjacent-pass interval.
    pub crests: Vec<Crest>,
    /// Largest measured crest height in mm.
    pub max_mm: Option<f64>,
    /// Arithmetic mean crest height in mm.
    pub mean_mm: Option<f64>,
    /// Area-weighted fraction of the named mesh face set within reach of a pass.
    pub coverage: f64,
    /// A representative uncovered point, when present.
    pub coverage_point_mm: Option<Point3>,
    /// Lowest signed normal thickness measured on the checked patch, in mm.
    pub penetration_mm: Option<f64>,
    /// Nominal surface point of lowest signed thickness.
    pub penetration_point_mm: Option<Point3>,
    /// Largest contact-to-contact gap on evaluated transects in mm.
    pub max_gap_mm: f64,
    /// Part-frame surface point in the largest measured pass gap.
    pub gap_point_mm: Option<Point3>,
}

impl Crest {
    /// Absolute discrepancy and permitted band around the crest, in mm.
    pub fn height_error_and_band(&self, spacing: f64, spacing_factor: f64) -> Option<(f64, f64)> {
        self.target_mm.map(|target| {
            (
                (self.height_mm - target).abs(),
                0.2 * target.abs() + spacing_factor * spacing,
            )
        })
    }
}

/// Signed local boundary height reconstructed from stock ray intervals.
///
/// The interval search is clamped to ±limit_mm. Select a limit appropriate
/// to the local feature so the ray cannot reach an unrelated stock surface.
/// Missing stock in the window returns the negative limit.
pub fn normal_height(
    sim: &Simulation,
    point: Point3,
    normal: Unit3,
    limit_mm: f64,
) -> Result<f64, Error> {
    if !limit_mm.is_finite() || limit_mm <= 0.0 {
        return Err(Error::Invalid(
            "normal probe limit must be finite and positive".into(),
        ));
    }
    let intervals = sim
        .ray_intervals(point.to_array(), normal.get().to_array())
        .map_err(Error::Oracle)?;
    Ok(intervals
        .into_iter()
        .rev()
        .find(|[start, end]| *start <= limit_mm && *end >= -limit_mm)
        .map_or(-limit_mm, |[_, end]| end.min(limit_mm)))
}

/// Finds the first intersection at or outward of the surface along its normal.
///
/// Each polyline segment sweeps a capsule. Ray intersections with the
/// line-cylinder portion and both finite endpoints give the exact
/// point-to-segment distance crossing, independent of simulator stock queries.
pub fn ball_envelope_height(
    surface: Point3,
    normal: Unit3,
    radius_mm: f64,
    centerlines: &[Vec<Point3>],
) -> Option<f64> {
    if !surface.is_finite() || !radius_mm.is_finite() || radius_mm <= 0.0 {
        return None;
    }
    let direction = normal.get();
    let distance = |center: Point3| {
        let w = surface - center;
        let t = -w.dot(direction);
        let square = radius_mm.powi(2) - (w + direction * t).length_squared();
        let half = square.sqrt();
        (half.is_finite() && t + half >= 0.0).then_some((t - half).max(0.0))
    };
    let mut first = f64::INFINITY;
    for line in centerlines {
        for hit in line.iter().filter_map(|&c| distance(c)) {
            first = first.min(hit);
        }
        for pair in line.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let segment = b - a;
            let length = segment.length();
            if length <= 1e-12 || !length.is_finite() {
                continue;
            }
            let axis = segment / length;
            let w = surface - a;
            let dp = direction - axis * direction.dot(axis);
            let wp = w - axis * w.dot(axis);
            let aa = dp.length_squared();
            let bb = wp.dot(dp);
            let cc = wp.length_squared() - radius_mm.powi(2);
            let axial = w.dot(axis);
            let slope = direction.dot(axis);
            if (0.0..=length).contains(&axial) && cc <= 0.0 {
                return Some(0.0);
            }
            if aa <= 1e-24 {
                continue;
            }
            let discriminant = bb.powi(2) - aa * cc;
            if discriminant < 0.0 {
                continue;
            }
            let root = discriminant.sqrt();
            let t = ((-bb - root) / aa).max(0.0);
            if t <= (-bb + root) / aa && (0.0..=length).contains(&(axial + t * slope)) {
                first = first.min(t);
            }
        }
    }
    first.is_finite().then_some(first)
}

#[derive(Clone, Copy)]
struct Cut {
    points: [Point3; 2],
    axes: [Unit3; 2],
    on_surface: [bool; 2],
    span: usize,
    item: usize,
}

fn cuts(case: &Case, spec: &CuspSpec, faces: &BTreeSet<FaceId>) -> Result<Vec<Cut>, Error> {
    let op = case
        .operations
        .iter()
        .find(|op| op.path.op.0 == spec.operation)
        .ok_or_else(|| Error::Invalid(format!("unknown cusp operation {}", spec.operation)))?;
    let on_face =
        |source: &[u32]| source.is_empty() || source.iter().any(|&id| faces.contains(&FaceId(id)));
    let mut cuts = Vec::new();
    for (span, current) in op.path.spans.iter().enumerate() {
        match current {
            Span::ConstantAxis { axis, moves } => {
                for (item, motion) in moves.iter().enumerate().filter(|(_, motion)| {
                    motion.kind == MoveKind::Cut && on_face(&motion.tag.source)
                }) {
                    let chord = case.tolerance_mm * 0.25;
                    let count = motion.curve.segments_for_chord_error(chord);
                    if count == 0 || count > 100_000 {
                        return Err(Error::Invalid(
                            "invalid or too finely sampled cusp curve".into(),
                        ));
                    }
                    cuts.extend(motion.curve.flatten(chord).windows(2).map(|pair| Cut {
                        points: [pair[0], pair[1]],
                        axes: [*axis; 2],
                        on_surface: [false; 2],
                        span,
                        item,
                    }));
                }
            }
            Span::Simultaneous { samples, .. } => {
                for (i, pair) in samples.windows(2).enumerate().filter(|(_, pair)| {
                    pair[1].kind == MoveKind::Cut && on_face(&pair[1].tag.source)
                }) {
                    cuts.push(Cut {
                        points: [
                            pair[0].contact.map_or(pair[0].tip, |contact| contact.point),
                            pair[1].contact.map_or(pair[1].tip, |contact| contact.point),
                        ],
                        axes: [pair[0].axis, pair[1].axis],
                        on_surface: [pair[0].contact.is_some(), pair[1].contact.is_some()],
                        span,
                        item: i + 1,
                    });
                }
            }
            Span::Spline {
                axis,
                curve,
                kind: MoveKind::Cut,
                tag,
                ..
            } if on_face(&tag.source) => {
                let polyline = curve
                    .linearize(case.tolerance_mm * crate::sweep::CHORD_FRACTION)
                    .map_err(|error| {
                        Error::Invalid(format!("Cusp spline at span {span}: {error}"))
                    })?;
                cuts.extend(polyline.points.windows(2).map(|pair| Cut {
                    points: [pair[0], pair[1]],
                    axes: [*axis; 2],
                    on_surface: [false; 2],
                    span,
                    item: 0,
                }));
            }
            _ => {}
        }
    }
    Ok(cuts)
}

struct Chart<'a> {
    spec: &'a CuspSpec,
    along: Unit3,
    across: Unit3,
    view_height: f64,
}

impl Chart<'_> {
    fn x(&self, point: Point3) -> f64 {
        (point - self.spec.origin_mm).dot(self.along.get())
    }

    fn y(&self, point: Point3) -> f64 {
        (point - self.spec.origin_mm).dot(self.across.get())
    }

    fn projected_cuts(&self, cuts: &[Cut]) -> Vec<ProjectedCut> {
        cuts.iter()
            .map(|cut| ProjectedCut {
                cut: *cut,
                points: std::array::from_fn(|i| {
                    let point = cut.points[i];
                    let contact = match &self.spec.target {
                        CuspTarget::SphereBall {
                            center_mm,
                            surface_radius_mm,
                            ball_radius_mm,
                            ..
                        } if !cut.on_surface[i] => {
                            let center = point + cut.axes[i].get() * *ball_radius_mm;
                            center_mm
                                + (center - center_mm).normalize_or_zero() * *surface_radius_mm
                        }
                        CuspTarget::FlatBall { radius_mm, .. } if !cut.on_surface[i] => {
                            point + (cut.axes[i].get() - self.spec.chart_axis.get()) * *radius_mm
                        }
                        _ => point,
                    };
                    Point2::new(self.x(contact), self.y(contact))
                }),
            })
            .collect()
    }

    fn contacts(&self, cuts: &[ProjectedCut], station: f64) -> Vec<(f64, Cut)> {
        let mut contacts = Vec::new();
        for cut in cuts {
            let [a, b] = cut.points;
            if (b.x - a.x).abs() <= 1e-12 || !(a.x.min(b.x)..=a.x.max(b.x)).contains(&station) {
                continue;
            }
            contacts.push((a.y + (b.y - a.y) * ((station - a.x) / (b.x - a.x)), cut.cut));
        }
        contacts.sort_by(|a, b| a.0.total_cmp(&b.0));
        contacts.dedup_by(|a, b| (a.0 - b.0).abs() <= 1e-8);
        contacts
    }

    fn profile(
        &self,
        bvh: &Bvh<'_>,
        faces: &BTreeSet<FaceId>,
        sim: &Simulation,
        station: f64,
        y: f64,
    ) -> Result<Option<ProfilePoint>, Error> {
        let axis = self.spec.chart_axis;
        let origin = self.spec.origin_mm
            + self.along.get() * station
            + self.across.get() * y
            + axis.get() * self.view_height;
        let down = Unit3::new(-axis.get())
            .ok_or_else(|| Error::Invalid("invalid crest chart direction".into()))?;
        let Some(hit) = bvh
            .ray_cast(origin, down, f64::INFINITY)
            .filter(|hit| faces.contains(&hit.face))
        else {
            return Ok(None);
        };
        let jacobian = hit.normal.get().dot(axis.get());
        if jacobian <= 1e-6 {
            return Ok(None);
        }
        let point = hit.point;
        let grid = sim.sampling_grid();
        let coordinates = point.to_array();
        let outward = hit.normal.get().to_array();
        // At a cropped blank edge the inward half of the probe can lie
        // outside the simulated stock. It offers no penetration evidence.
        let edge_tolerance = 1e-9;
        if (0..3).any(|axis| {
            let lower = coordinates[axis] - grid.min[axis];
            let upper = grid.max[axis] - coordinates[axis];
            lower < -edge_tolerance
                || upper < -edge_tolerance
                || (lower <= edge_tolerance && outward[axis] > 0.0)
                || (upper <= edge_tolerance && outward[axis] <= 0.0)
        }) {
            return Ok(None);
        }
        let height = normal_height(sim, point, hit.normal, self.spec.probe_mm)?;
        Ok(Some(ProfilePoint {
            point,
            height,
            y,
            target: None,
        }))
    }
}

struct ProjectedCut {
    cut: Cut,
    points: [Point2; 2],
}

impl ProjectedCut {
    fn squared_distance(&self, point: Point2) -> f64 {
        let [a, b] = self.points;
        let delta = b - a;
        let fraction = if delta.length_squared() > 1e-24 {
            ((point - a).dot(delta) / delta.length_squared()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        point.distance_squared(a + delta * fraction)
    }
}

fn coverage(
    case: &Case,
    chart: &Chart<'_>,
    faces: &BTreeSet<FaceId>,
    cuts: &[ProjectedCut],
    spacing: f64,
) -> Result<(f64, Option<Point3>), Error> {
    // Equal-area stratification over the mesh in stable triangle order.
    // Limiting the whole-part sample count also bounds work on real parts.
    let total_area = (0..case.part.triangles().len() as u32)
        .filter_map(|i| case.part.triangle_area(i))
        .sum::<f64>();
    let density = (total_area / 4_096.0).sqrt().max(spacing / 2.0);
    let samples =
        sample_surface(&case.part, density, 0x4355_5350).map_err(crate::case::geom_error)?;
    let mut scoped = 0;
    let mut covered = 0;
    let mut worst = None;
    let mut largest = 0.0;
    for sample in samples.iter().filter(|sample| faces.contains(&sample.face)) {
        let point = sample.point;
        let projected = Point2::new(chart.x(point), chart.y(point));
        let gap = cuts
            .iter()
            .map(|cut| cut.squared_distance(projected))
            .fold(f64::INFINITY, f64::min);
        scoped += 1;
        if gap <= chart.spec.reach_mm.powi(2) {
            covered += 1;
        } else if gap > largest {
            largest = gap;
            worst = Some(point);
        }
    }
    Ok((
        if scoped > 0 {
            f64::from(covered) / f64::from(scoped)
        } else {
            0.0
        },
        worst,
    ))
}

struct ProfilePoint {
    point: Point3,
    height: f64,
    y: f64,
    target: Option<f64>,
}

fn check_spec(spec: &CuspSpec, spacing: f64) -> Result<(), Error> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    let good_target = match &spec.target {
        CuspTarget::Unspecified => true,
        CuspTarget::AtMost { max_height_mm } => max_height_mm.is_finite() && *max_height_mm >= 0.0,
        CuspTarget::FlatBall {
            radius_mm,
            stepover_mm,
        } => positive(*radius_mm) && positive(*stepover_mm) && *stepover_mm <= 2.0 * radius_mm,
        CuspTarget::SphereBall {
            center_mm,
            surface_radius_mm,
            ball_radius_mm,
            centers_mm,
        } => {
            center_mm.is_finite()
                && positive(*surface_radius_mm)
                && positive(*ball_radius_mm)
                && !centers_mm.is_empty()
                && centers_mm
                    .iter()
                    .all(|line| line.len() >= 2 && line.iter().all(|p| p.is_finite()))
        }
    };
    if !spec.origin_mm.is_finite()
        || spec.stations_mm.is_empty()
        || spec.stations_mm.iter().any(|x| !x.is_finite())
        || spec.stations_mm.windows(2).any(|pair| pair[0] >= pair[1])
        || !positive(spec.probe_mm)
        || !positive(spec.max_gap_mm)
        || !positive(spec.reach_mm)
        || !(0.0..=1.0).contains(&spec.min_coverage)
        || !spec.spacing_factor.is_finite()
        || spec.spacing_factor < 0.0
        || !positive(spacing)
        || !good_target
    {
        return Err(Error::Invalid(format!(
            "invalid cusp specification for {}",
            spec.face_set
        )));
    }
    Ok(())
}

fn sample_count(width: f64, pitch: f64) -> Result<usize, Error> {
    let samples = (width / pitch).ceil().max(1.0);
    if !samples.is_finite() || samples > 100_000.0 {
        return Err(Error::Invalid("cusp profile exceeds sample budget".into()));
    }
    Ok(samples as usize)
}

fn measure_one(
    case: &Case,
    spec: &CuspSpec,
    bvh: &Bvh<'_>,
    sim: &Simulation,
    spacing: f64,
) -> Result<CuspMetrics, Error> {
    check_spec(spec, spacing)?;
    let faces = case
        .face_sets
        .get(&spec.face_set)
        .ok_or_else(|| Error::Invalid(format!("unknown cusp face set {}", spec.face_set)))?;
    let cuts = cuts(case, spec, faces)?;
    let normal = spec.chart_axis.get();
    let project = |delta: Vec3| delta - normal * delta.dot(normal);
    let along = cuts
        .iter()
        .map(|cut| project(cut.points[1] - cut.points[0]))
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .and_then(Unit3::new)
        .unwrap_or(spec.along_hint)
        .get();
    let along = Unit3::new(project(if along.dot(spec.along_hint.get()) < 0.0 {
        -along
    } else {
        along
    }))
    .ok_or_else(|| Error::Invalid("crest chart hint is parallel to its normal".into()))?;
    let across = Unit3::new(normal.cross(along.get()))
        .ok_or_else(|| Error::Invalid("invalid crest across-pass direction".into()))?;
    let mut chart = Chart {
        spec,
        along,
        across,
        view_height: 0.0,
    };
    let mut range = [f64::INFINITY, f64::NEG_INFINITY];
    for p in case.part.vertices() {
        let y = chart.y(*p);
        range = [range[0].min(y), range[1].max(y)];
        chart.view_height = chart.view_height.max((*p - spec.origin_mm).dot(normal));
    }
    chart.view_height += 1.0;
    let steps = sample_count(range[1] - range[0], spacing / 2.0)?;
    if steps.saturating_mul(spec.stations_mm.len()) > 2_000_000 {
        return Err(Error::Invalid("cusp transects exceed sample budget".into()));
    }
    let cuts = chart.projected_cuts(&cuts);
    let (covered, coverage_point_mm) = coverage(case, &chart, faces, &cuts, spacing)?;
    let mut metrics = CuspMetrics {
        coverage: covered,
        coverage_point_mm,
        ..Default::default()
    };
    for (transect, &station) in spec.stations_mm.iter().enumerate() {
        let contacts = chart.contacts(&cuts, station);
        for i in 0..steps {
            let y = range[0] + (range[1] - range[0]) * ((i as f64 + 0.5) / steps as f64);
            let Some(point) = chart.profile(bvh, faces, sim, station, y)? else {
                continue;
            };
            if metrics
                .penetration_mm
                .is_none_or(|previous| point.height < previous)
            {
                metrics.penetration_mm = Some(point.height);
                metrics.penetration_point_mm = Some(point.point);
            }
        }
        for pair in contacts.windows(2) {
            let [(start, first), (end, second)] = [pair[0], pair[1]];
            let length = end - start;
            let samples = sample_count(length, spacing / 4.0)?.max(3);
            let mut profile = Vec::with_capacity(samples);
            for i in 0..samples {
                let y = start + length * ((i as f64 + 0.5) / samples as f64);
                let Some(mut point) = chart.profile(bvh, faces, sim, station, y)? else {
                    break;
                };
                point.target = spec.target.height(point.point, spec.chart_axis);
                profile.push(point);
            }
            // Reject truncated intervals that end at a seam or the part edge.
            if profile.len() != samples {
                continue;
            }
            let Some(worst) = profile.iter().max_by(|a, b| a.height.total_cmp(&b.height)) else {
                continue;
            };
            let target = profile
                .iter()
                .map(|point| point.target)
                .try_fold(0.0_f64, |maximum, target| target.map(|t| maximum.max(t)));
            let nearest = if worst.y - start <= end - worst.y {
                first
            } else {
                second
            };
            if length > metrics.max_gap_mm {
                metrics.max_gap_mm = length;
                metrics.gap_point_mm = Some(worst.point);
            }
            metrics.crests.push(Crest {
                transect,
                interval_mm: [start, end],
                height_mm: worst.height,
                target_mm: target,
                point_mm: worst.point,
                span: nearest.span,
                item: nearest.item,
            });
        }
    }
    if !metrics.crests.is_empty() {
        metrics.max_mm = metrics.crests.iter().map(|c| c.height_mm).reduce(f64::max);
        metrics.mean_mm = Some(
            metrics.crests.iter().map(|c| c.height_mm).sum::<f64>() / metrics.crests.len() as f64,
        );
    }
    Ok(metrics)
}

/// Measures the case's configured crest checks from final simulated stock.
pub fn measure(
    case: &Case,
    sim: &Simulation,
    spacing: f64,
) -> Result<BTreeMap<String, CuspMetrics>, Error> {
    if case.cusp.is_empty() {
        return Ok(BTreeMap::new());
    }
    let bvh = Bvh::new(&case.part);
    let mut results = BTreeMap::new();
    for spec in &case.cusp {
        let result = measure_one(case, spec, &bvh, sim, spacing)?;
        if results.insert(spec.face_set.clone(), result).is_some() {
            return Err(Error::Invalid(format!(
                "duplicate cusp face set {}",
                spec.face_set
            )));
        }
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blade_profile_requires_stock_behind_the_root_edge() -> Result<(), Error> {
        use chipwise_dexel::stock::Settings;
        use chipwise_sim::verdict::simulate_poses;

        let case = crate::cases()
            .into_iter()
            .find(|case| case.id == crate::coupon::blade::BLADE_CASE_ID)
            .expect("registered blade coupon");
        let sim = simulate_poses(&[], case.stock, &BTreeMap::new(), None, Settings::default())
            .map_err(Error::Oracle)?;
        let spec = &case.cusp[0];
        let faces = &case.face_sets[&spec.face_set];
        let bvh = Bvh::new(&case.part);
        let chart = Chart {
            spec,
            along: Unit3::X,
            across: Unit3::Z,
            view_height: 20.0,
        };
        assert!(chart.profile(&bvh, faces, &sim, 7.0, 2.5)?.is_none());
        assert!(chart.profile(&bvh, faces, &sim, 7.0, 2.54)?.is_some());
        Ok(())
    }

    #[test]
    fn capsule_oracle_matches_flat_crest_formula() {
        let paths = [-1.0, 1.0].map(|y| vec![Point3::new(-5.0, y, 3.0), Point3::new(5.0, y, 3.0)]);
        let height = ball_envelope_height(Point3::ZERO, Unit3::Z, 3.0, &paths).unwrap();
        assert!((height - (3.0 - 8.0_f64.sqrt())).abs() < 1e-12);
        assert_eq!(
            ball_envelope_height(Point3::new(5.0, 0.0, 0.0), Unit3::Z, 3.0, &paths),
            Some(height)
        );
        assert_eq!(
            ball_envelope_height(Point3::new(9.0, 0.0, 0.0), Unit3::Z, 3.0, &paths),
            None
        );
    }
}
