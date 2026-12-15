use std::{
    collections::BTreeSet,
    f64::consts::{PI, TAU},
};

use chipwise_camcore::{
    pipeline::{OpInput, PlanEnv, PlanError},
    select::Target,
};
use chipwise_geom::{
    Bvh, ClosestHit, FaceId, Point3, Polyline3, SurfaceHint, TriMesh, Unit3, Vec3,
    region::restrict_faces, tolerance::ToleranceStage,
};
use chipwise_toolpath::OpId;

use super::{SwarfInput, SwarfOptions, SwarfStationPair, SwarfSynchronization, invalid};

pub(super) const MAX_SAMPLES: usize = 100_000;

#[derive(Clone, Copy)]
pub(super) struct Ruling {
    pub lower: Point3,
    pub upper: Point3,
    pub axis: Unit3,
    pub length: f64,
    pub mid: Point3,
    pub normal: Unit3,
    pub contact: Point3,
    pub face: FaceId,
}

pub(super) struct Wall {
    pub face: Option<FaceId>,
    pub mesh: Option<TriMesh>,
    pub rulings: Vec<Ruling>,
    pub analytic: bool,
}

pub(super) fn walls(
    input: &SwarfInput,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: SwarfOptions,
) -> Result<Vec<Wall>, PlanError> {
    let targets = match &job.selection().target {
        Target::Faces(faces) => faces.iter().copied().collect::<BTreeSet<_>>(),
        Target::WholePart => env.part.face_of().iter().copied().collect(),
    };
    if targets.is_empty() {
        return Err(invalid(
            &job.op,
            None,
            "Select at least one face on the swarf part.",
        ));
    }
    if let Some(id) = targets
        .iter()
        .find(|&&id| env.part.face_triangle_ranges(id).is_empty())
    {
        return Err(invalid(
            &job.op,
            None,
            format!("Swarf face {} has no triangles.", id.0),
        ));
    }
    match input {
        SwarfInput::Guides { lower, upper } | SwarfInput::PairedGuides { lower, upper, .. } => {
            let mesh = if matches!(job.selection().target, Target::Faces(_)) {
                Some(submesh(
                    env.part,
                    &targets.iter().copied().collect::<Vec<_>>(),
                    &job.op,
                )?)
            } else {
                None
            };
            let synchronization = match input {
                SwarfInput::PairedGuides {
                    synchronization, ..
                } => Some(synchronization),
                _ => None,
            };
            let rails = Rails::with_direction(
                lower.clone(),
                upper.clone(),
                &job.op,
                None,
                synchronization.is_none(),
            )?;
            let pairs = match synchronization {
                Some(SwarfSynchronization::Manual { pairs }) => rails.sample_manual(
                    pairs,
                    &job.op,
                    options.max_segment_mm,
                    env.tolerance.share(ToleranceStage::Tessellation),
                )?,
                _ => rails.sample(&job.op, None, options.max_segment_mm)?,
            };
            let bvh = mesh.as_ref().map(Bvh::new);
            let rulings = fit(
                &pairs,
                bvh.as_ref().unwrap_or(env.part_bvh),
                job,
                env,
                options,
                None,
                None,
            )?;
            Ok(vec![Wall {
                face: None,
                mesh,
                rulings,
                analytic: false,
            }])
        }
        SwarfInput::Faces { toward_spindle } => targets
            .into_iter()
            .map(|face| face_wall(face, *toward_spindle, job, env, options))
            .collect(),
    }
}

fn submesh(mesh: &TriMesh, faces: &[FaceId], op: &OpId) -> Result<TriMesh, PlanError> {
    restrict_faces(mesh, faces)
        .materialize(mesh)
        .map_err(|err| invalid(op, None, format!("Cannot extract swarf faces. {err}")))
}

fn face_wall(
    face: FaceId,
    toward: Unit3,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: SwarfOptions,
) -> Result<Wall, PlanError> {
    env.cancellation.check(&job.op, super::Stage::Pattern)?;
    let mesh = submesh(env.part, &[face], &job.op)?;
    let edges = mesh.boundary_edges();
    let hint = mesh
        .faces()
        .first()
        .map_or(SurfaceHint::Freeform, |face| face.hint);
    let location = mesh.vertices().first().copied();
    let make_error = |message: &str| face_error(&job.op, Some(face), location, message);
    let vertices = mesh.vertices();
    let pairs = match hint {
        SurfaceHint::Plane { normal, offset_mm } => {
            let axis = Unit3::new(toward.get() - normal.get() * normal.get().dot(toward.get()))
                .ok_or_else(|| make_error("the spindle direction is normal to the plane"))?;
            let across = normal.get().cross(axis.get());
            let trim = |station: f64| {
                let points = trim_intersections(vertices, &edges, station, |p| across.dot(p));
                extremes(points, |p| axis.get().dot(p))
                    .map(|pair| pair.map(|p| p + normal.get() * (offset_mm - normal.get().dot(p))))
            };
            let mut stations: Vec<_> = edges
                .iter()
                .flatten()
                .map(|&i| across.dot(vertices[i as usize]))
                .collect();
            order_stations(&mut stations);
            let mut pairs = sampled_stations(
                &stations,
                &job.op,
                face,
                location,
                trim,
                options.max_segment_mm,
            )?;
            // Avoid an ambiguous source-face witness exactly on a neighboring trim.
            inset_ends(&mut pairs);
            pairs
        }
        SurfaceHint::Cylinder {
            axis_point,
            axis,
            radius_mm,
        } => {
            let round = Round {
                origin: axis_point,
                axis,
                radius: radius_mm,
                slope: 0.0,
            };
            round.pairs(
                toward,
                &mesh,
                &edges,
                job,
                env,
                face,
                options.max_segment_mm,
            )?
        }
        SurfaceHint::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let round = Round {
                origin: apex,
                axis,
                radius: 0.0,
                slope: half_angle.tan(),
            };
            round.pairs(
                toward,
                &mesh,
                &edges,
                job,
                env,
                face,
                options.max_segment_mm,
            )?
        }
        SurfaceHint::Freeform => {
            let rails = mesh_rails(vertices, &edges, toward).map_err(make_error)?;
            let [lower, upper] = rails;
            let rails = Rails::new(lower, upper, &job.op, Some(face))?;
            let mut pairs = rails.sample(&job.op, Some(face), options.max_segment_mm)?;
            inset_ends(&mut pairs);
            pairs
        }
        SurfaceHint::Sphere { .. } | SurfaceHint::Torus { .. } => {
            return Err(make_error("the analytic surface is not ruled"));
        }
    };
    let analytic = !matches!(hint, SurfaceHint::Freeform);
    let rulings = fit(
        &pairs,
        &Bvh::new(&mesh),
        job,
        env,
        options,
        analytic.then_some(hint),
        Some(face),
    )?;
    Ok(Wall {
        face: Some(face),
        mesh: Some(mesh),
        rulings,
        analytic,
    })
}

fn face_error(op: &OpId, face: Option<FaceId>, point: Option<Point3>, message: &str) -> PlanError {
    invalid(
        op,
        point,
        face.map_or_else(
            || format!("Swarf guides: {message}."),
            |id| format!("Swarf face {}: {message}.", id.0),
        ),
    )
}

fn inset_ends(pairs: &mut [[Point3; 2]]) {
    if pairs.len() < 2 || pairs.first() == pairs.last() {
        return;
    }
    let n = pairs.len() - 1;
    for i in 0..2 {
        pairs[0][i] = pairs[0][i].lerp(pairs[1][i], 1e-6);
        pairs[n][i] = pairs[n][i].lerp(pairs[n - 1][i], 1e-6);
    }
}

fn order_stations(stations: &mut Vec<f64>) {
    stations.sort_by(f64::total_cmp);
    stations.dedup_by(|a, b| (*a - *b).abs() <= 1e-10);
}

fn trim_intersections(
    vertices: &[Point3],
    edges: &[[u32; 2]],
    station: f64,
    coordinate: impl Fn(Point3) -> f64,
) -> Vec<Option<Point3>> {
    edges
        .iter()
        .flat_map(|edge| {
            let [a, b] = edge.map(|i| vertices[i as usize]);
            let (t0, t1) = (coordinate(a), coordinate(b));
            intersection(a, b, t0, t1, station)
        })
        .collect()
}

fn intersection(a: Point3, b: Point3, t0: f64, t1: f64, station: f64) -> [Option<Point3>; 2] {
    if (t1 - t0).abs() <= 1e-10 {
        if (station - t0).abs() <= 1e-10 {
            [Some(a), Some(b)]
        } else {
            [None, None]
        }
    } else if station >= t0.min(t1) - 1e-10 && station <= t0.max(t1) + 1e-10 {
        [
            Some(a.lerp(b, ((station - t0) / (t1 - t0)).clamp(0.0, 1.0))),
            None,
        ]
    } else {
        [None, None]
    }
}

fn extremes(
    points: Vec<Option<Point3>>,
    coordinate: impl Fn(Point3) -> f64,
) -> Option<[Point3; 2]> {
    let mut points = points.into_iter().flatten();
    let first = points.next()?;
    let mut ends = [first; 2];
    for p in points {
        if coordinate(p) < coordinate(ends[0]) {
            ends[0] = p;
        }
        if coordinate(p) > coordinate(ends[1]) {
            ends[1] = p;
        }
    }
    Some(ends)
}

fn sampled_stations(
    stations: &[f64],
    op: &OpId,
    face: FaceId,
    location: Option<Point3>,
    pair: impl Fn(f64) -> Option<[Point3; 2]>,
    max_segment: f64,
) -> Result<Vec<[Point3; 2]>, PlanError> {
    let error = |message| face_error(op, Some(face), location, message);
    let Some((&first, _)) = stations.split_first().filter(|(_, rest)| !rest.is_empty()) else {
        return Err(error("the boundary has no transverse span"));
    };
    let mut out =
        vec![pair(first).ok_or_else(|| error("cannot intersect the lower and upper trims"))?];
    for interval in stations.windows(2) {
        let [a, b] = [interval[0], interval[1]];
        let from = out[out.len() - 1];
        let to = pair(b).ok_or_else(|| error("cannot intersect the lower and upper trims"))?;
        let length = from[0].distance(to[0]).max(from[1].distance(to[1]));
        let n = (length / max_segment).ceil().max(1.0);
        if !n.is_finite() || out.len() as f64 + n > MAX_SAMPLES as f64 {
            return Err(error(
                "the maximum segment length requires too many samples",
            ));
        }
        for i in 1..=n as usize {
            let t = i as f64 / n;
            out.push(
                pair(a + (b - a) * t)
                    .ok_or_else(|| error("cannot intersect the lower and upper trims"))?,
            );
        }
    }
    Ok(out)
}

struct Round {
    origin: Point3,
    axis: Unit3,
    radius: f64,
    slope: f64,
}

impl Round {
    #[allow(clippy::too_many_arguments)]
    fn pairs(
        &self,
        toward: Unit3,
        mesh: &TriMesh,
        edges: &[[u32; 2]],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        face: FaceId,
        max_segment: f64,
    ) -> Result<Vec<[Point3; 2]>, PlanError> {
        let axis = self.axis.get();
        let origin = self.origin;
        let vertices = mesh.vertices();
        let location = vertices.first().copied();
        let error = |message| face_error(&job.op, Some(face), location, message);
        let height = |p: Point3| (p - origin).dot(axis);
        let radial = |p: Point3| p - origin - axis * height(p);
        let x = edges
            .iter()
            .flatten()
            .find_map(|&i| Unit3::new(radial(vertices[i as usize])))
            .ok_or_else(|| error("the trim lies on the analytic axis"))?
            .get();
        let y = axis.cross(x);
        let azimuth = |p: Point3| {
            let v = p - origin;
            v.dot(y).atan2(v.dot(x)).rem_euclid(TAU)
        };
        let mut angles: Vec<_> = edges
            .iter()
            .flatten()
            .map(|&i| azimuth(vertices[i as usize]))
            .collect();
        order_stations(&mut angles);
        let Some((&first, &last)) = angles.first().zip(angles.last()) else {
            return Err(error("no boundary edges"));
        };
        let open_seam = open_round_seam(
            edges
                .iter()
                .map(|edge| edge.map(|i| azimuth(vertices[i as usize]))),
        );
        let seam = open_seam.unwrap_or_else(|| {
            angles
                .windows(2)
                .map(|w| (w[1] - w[0], w[0].midpoint(w[1])))
                .chain([(first + TAU - last, (first + TAU).midpoint(last))])
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map_or(0.0, |(_, mid)| mid)
        });
        let angle = |p| (azimuth(p) - seam).rem_euclid(TAU);
        let angular_edges: Vec<_> = edges
            .iter()
            .map(|e| {
                let [a, b] = e.map(|i| vertices[i as usize]);
                let t0 = angle(a);
                let t1 = t0 + (angle(b) - t0 + PI).rem_euclid(TAU) - PI;
                (a, b, t0, t1)
            })
            .collect();
        let closed = open_seam.is_none();
        let mut stations: Vec<_> = angles.iter().map(|&a| (a - seam).rem_euclid(TAU)).collect();
        if closed {
            stations.extend([0.0, TAU]);
        }
        order_stations(&mut stations);
        let sign = toward.get().dot(axis);
        if sign.abs() < 1e-8 {
            return Err(error(
                "the spindle direction is perpendicular to the analytic axis",
            ));
        }
        let trim = |t: f64| {
            let points = angular_edges
                .iter()
                .flat_map(|&(a, b, t0, t1)| {
                    [-TAU, 0.0, TAU]
                        .into_iter()
                        .flat_map(move |s| intersection(a, b, t0, t1, t + s))
                })
                .collect();
            let (sin, cos) = (t + seam).sin_cos();
            let ray = x * cos + y * sin;
            extremes(points, |p| height(p) * sign).map(|ends| {
                ends.map(|p| {
                    let z = height(p);
                    origin + axis * z + ray * (self.radius + self.slope * z)
                })
            })
        };
        let radius = vertices
            .iter()
            .map(|&p| radial(p).length())
            .fold(0.0_f64, f64::max);
        let tool_radius = env.assembly.cutter().profile().max_radius() + job.allowance;
        let sagitta = env.tolerance.share(ToleranceStage::Tessellation);
        let spacing = (8.0 * sagitta / (radius + tool_radius)).sqrt() * radius;
        let mut pairs = sampled_stations(
            &stations,
            &job.op,
            face,
            location,
            trim,
            max_segment.min(spacing),
        )?;
        if closed {
            let first = pairs[0];
            let n = pairs.len() - 1;
            pairs[n] = first;
        } else {
            inset_ends(&mut pairs);
        }
        Ok(pairs)
    }
}

fn open_round_seam(edges: impl Iterator<Item = [f64; 2]>) -> Option<f64> {
    // Union the minor angular arcs covered by boundary edges. An open
    // gap can be narrower than an ordinary edge of a tessellated trim.
    let mut covered = Vec::new();
    for [a, b] in edges {
        let (lo, hi) = (a.min(b), a.max(b));
        if hi - lo <= PI {
            covered.push([lo, hi]);
        } else {
            covered.extend([[0.0, lo], [hi, TAU]]);
        }
    }
    covered.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let &[first, _] = covered.first()?;
    let mut end = first;
    let (mut gap, mut seam) = (0.0, 0.0);
    for [lo, hi] in covered {
        if lo - end > gap {
            (gap, seam) = (lo - end, lo.midpoint(end));
        }
        end = end.max(hi);
    }
    let wrap = first + TAU - end;
    if wrap > gap {
        (gap, seam) = (wrap, (first + TAU).midpoint(end));
    }
    (gap > 1e-10).then_some(seam)
}

fn mesh_rails(
    vertices: &[Point3],
    edges: &[[u32; 2]],
    toward: Unit3,
) -> Result<[Vec<Point3>; 2], &'static str> {
    let origin = *vertices.first().ok_or("the selected face has no trim")?;
    let axial = |p: Point3| (p - origin).dot(toward.get());
    let (mut min, mut max) = (0.0_f64, 0.0_f64);
    for &p in vertices {
        min = min.min(axial(p));
        max = max.max(axial(p));
    }
    let span = max - min;
    if !span.is_finite() || span <= 0.0 {
        return Err("cannot identify the trims from this spindle direction; supply paired guides");
    }
    let rail = |upper| {
        let selected = edges
            .iter()
            .copied()
            .filter(|edge| {
                let [a, b] = edge.map(|i| vertices[i as usize]);
                let middle = (axial(a).midpoint(axial(b)) - min) / span;
                let along = (axial(a) - axial(b)).abs();
                along <= 0.65 * a.distance(b)
                    && if upper {
                        middle >= 0.65
                    } else {
                        middle <= 0.35
                    }
            })
            .collect();
        unique_chain(vertices, selected)
    };
    Ok([
        rail(false)
            .ok_or("cannot identify one lower trim; supply a lower guide and an upper guide")?,
        rail(true)
            .ok_or("cannot identify one upper trim; supply a lower guide and an upper guide")?,
    ])
}

fn unique_chain(vertices: &[Point3], edges: BTreeSet<[u32; 2]>) -> Option<Vec<Point3>> {
    use std::collections::BTreeMap;
    let mut neighbors: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &[a, b] in &edges {
        neighbors.entry(a).or_default().push(b);
        neighbors.entry(b).or_default().push(a);
    }
    if neighbors.values().any(|others| others.len() > 2) {
        return None;
    }
    let mut i = neighbors
        .iter()
        .find_map(|(&i, n)| (n.len() == 1).then_some(i))
        .or_else(|| neighbors.keys().next().copied())?;
    let mut points = vec![vertices[i as usize]];
    let mut remaining = edges;
    while let Some(next) = neighbors[&i]
        .iter()
        .copied()
        .find(|&next| remaining.remove(&[i.min(next), i.max(next)]))
    {
        i = next;
        points.push(vertices[i as usize]);
    }
    remaining.is_empty().then_some(points)
}

struct Rails {
    lower: Polyline3,
    upper: Polyline3,
}

impl Rails {
    fn new(
        lower: Vec<Point3>,
        upper: Vec<Point3>,
        op: &OpId,
        face: Option<FaceId>,
    ) -> Result<Self, PlanError> {
        Self::with_direction(lower, upper, op, face, true)
    }

    fn with_direction(
        lower: Vec<Point3>,
        mut upper: Vec<Point3>,
        op: &OpId,
        face: Option<FaceId>,
        align: bool,
    ) -> Result<Self, PlanError> {
        let error = |message| face_error(op, face, lower.first().copied(), message);
        if lower.len() < 2 || upper.len() < 2 || lower.iter().chain(&upper).any(|p| !p.is_finite())
        {
            return Err(error("each boundary needs two distinct finite points"));
        }
        let ends = lower
            .first()
            .zip(lower.last())
            .zip(upper.first().zip(upper.last()));
        let Some(((a, b), (c, d))) = ends else {
            return Err(error("each boundary needs two distinct finite points"));
        };
        if (a == b) != (c == d) {
            return Err(error(
                "upper and lower boundaries must both be open or both closed",
            ));
        }
        if align && a == b && upper.len() > 2 {
            upper.pop();
            let n = upper.len();
            if let Some((start, _)) = upper
                .iter()
                .enumerate()
                .min_by(|(_, x), (_, y)| a.distance(**x).total_cmp(&a.distance(**y)))
            {
                upper.rotate_left(start);
                if lower[1].distance(upper[n - 1]) < lower[1].distance(upper[1]) {
                    upper[1..].reverse();
                }
                upper.push(upper[0]);
            }
        } else if align && a.distance(*d) + b.distance(*c) < a.distance(*c) + b.distance(*d) {
            upper.reverse();
        }
        let location = lower.first().copied();
        let make = |points| {
            Polyline3::new(points)
                .ok()
                .filter(|line| line.length() > 0.0)
                .ok_or_else(|| {
                    face_error(
                        op,
                        face,
                        location,
                        "each boundary needs two distinct finite points",
                    )
                })
        };
        Ok(Self {
            lower: make(lower)?,
            upper: make(upper)?,
        })
    }

    fn sample(
        &self,
        op: &OpId,
        face: Option<FaceId>,
        max_segment: f64,
    ) -> Result<Vec<[Point3; 2]>, PlanError> {
        let length = self.lower.length().max(self.upper.length());
        let n = (length / max_segment).ceil().max(1.0);
        if !n.is_finite() || n >= MAX_SAMPLES as f64 {
            return Err(face_error(
                op,
                face,
                Some(self.lower.point_at(0.0)),
                "the maximum segment length requires too many samples",
            ));
        }
        // Include the corners of either rail. The union of arc-length
        // breakpoints preserves piecewise-linear guide geometry.
        let mut stations: Vec<_> = (0..=n as usize).map(|i| i as f64 / n).collect();
        for rail in [&self.lower, &self.upper] {
            stations.extend(
                (1..rail.points().len() - 1)
                    .filter_map(|i| rail.param_of_vertex(i).ok())
                    .map(|s| s / rail.length()),
            );
        }
        order_stations(&mut stations);
        if stations.len() > MAX_SAMPLES {
            return Err(face_error(
                op,
                face,
                Some(self.lower.point_at(0.0)),
                "the two guides have too many segments",
            ));
        }
        let pair = |s| {
            [
                self.lower.point_at(s * self.lower.length()),
                self.upper.point_at(s * self.upper.length()),
            ]
        };
        self.sample_stations(&stations, pair, op, face)
    }

    fn sample_manual(
        &self,
        pairs: &[SwarfStationPair],
        op: &OpId,
        max_segment: f64,
        tolerance: f64,
    ) -> Result<Vec<[Point3; 2]>, PlanError> {
        let error = |message| face_error(op, None, Some(self.lower.point_at(0.0)), message);
        if pairs.is_empty() || pairs.len() >= MAX_SAMPLES {
            return Err(error(
                "manual synchronization needs at least one station pair within the sample budget",
            ));
        }
        let rails = [&self.lower, &self.upper];
        let lengths = rails.map(|rail| rail.length());
        let closed = self.lower.points().first() == self.lower.points().last();
        let station = |i, rail: &Polyline3, point, label| {
            anchor_station(rail, point, closed, tolerance).ok_or_else(|| {
                face_error(
                    op,
                    None,
                    Some(point),
                    &format!("manual pair {i} needs a unique point on the {label} guide"),
                )
            })
        };
        let mut anchors = pairs
            .iter()
            .enumerate()
            .map(|(i, pair)| {
                Ok([
                    station(i + 1, rails[0], pair.lower, "lower")?,
                    station(i + 1, rails[1], pair.upper, "upper")?,
                ])
            })
            .collect::<Result<Vec<_>, PlanError>>()?;
        let origin = if closed { anchors[0] } else { [0.0; 2] };
        if closed {
            for anchor in &mut anchors {
                for j in 0..2 {
                    anchor[j] = (anchor[j] - origin[j]).rem_euclid(lengths[j]);
                }
            }
        } else if anchors[0] != [0.0; 2] {
            anchors.insert(0, [0.0; 2]);
        }
        if anchors.last() != Some(&lengths) {
            anchors.push(lengths);
        }
        let rounding = lengths.map(|length| 32.0 * f64::EPSILON * length);
        if anchors
            .windows(2)
            .any(|pair| (0..2).any(|j| pair[1][j] - pair[0][j] <= rounding[j]))
        {
            return Err(error(
                "manual station pairs must advance on both guides in their chosen directions",
            ));
        }
        let position = |i, station| {
            if closed && station == lengths[i] {
                return origin[i];
            }
            let s = origin[i] + station;
            if closed && s >= lengths[i] {
                s - lengths[i]
            } else {
                s
            }
        };
        let mut stations = vec![0.0];
        for interval in anchors.windows(2) {
            let [a, b] = [interval[0], interval[1]];
            let step = [(b[0] - a[0]), (b[1] - a[1])];
            let n = (step[0].max(step[1]) / max_segment).ceil().max(1.0);
            if n + stations.len() as f64 > MAX_SAMPLES as f64 {
                return Err(error(
                    "the maximum segment length requires too many samples",
                ));
            }
            stations.extend((1..n as usize).map(|i| a[0] + step[0] * i as f64 / n));
            stations.push(b[0]);
        }
        // A vertex changes the linear geometry of its rail. Transport upper
        // breakpoints into the lower parameter using the inverse of the pairing.
        for j in 0..2 {
            for i in 0..rails[j].points().len() {
                let raw = rails[j].param_of_vertex(i).expect("in-range vertex");
                let s = if closed {
                    (raw - origin[j]).rem_euclid(lengths[j])
                } else {
                    raw
                };
                stations.push(remap_station(s, j, 0, &anchors));
            }
        }
        // A corner transported through the inverse mapping can land a few
        // ulps from a mandatory anchor. Preserve the anchor's exact station.
        for s in &mut stations {
            let i = anchors
                .partition_point(|a| a[0] < *s)
                .clamp(1, anchors.len() - 1);
            if let Some(a) = anchors[i - 1..=i]
                .iter()
                .find(|a| (a[0] - *s).abs() <= rounding[0])
            {
                *s = a[0];
            }
        }
        stations.sort_by(f64::total_cmp);
        stations.dedup_by(|a, b| (*a - *b).abs() <= rounding[0]);
        if stations.len() > MAX_SAMPLES {
            return Err(error("the two guides have too many segments"));
        }
        let pair = |s| {
            let s = [s, remap_station(s, 0, 1, &anchors)];
            std::array::from_fn(|i| rails[i].point_at(position(i, s[i])))
        };
        self.sample_stations(&stations, pair, op, None)
    }

    fn sample_stations(
        &self,
        stations: &[f64],
        pair: impl Fn(f64) -> [Point3; 2],
        op: &OpId,
        face: Option<FaceId>,
    ) -> Result<Vec<[Point3; 2]>, PlanError> {
        let mut samples = vec![pair(stations[0])];
        for interval in stations.windows(2) {
            let mut pending = vec![(interval[0], interval[1], 0)];
            while let Some((a, b, depth)) = pending.pop() {
                let next = pair(b);
                if let Some(&previous) = samples.last()
                    && (previous == next || aligned(previous, next))
                {
                    if samples.last() != Some(&next) {
                        if samples.len() == MAX_SAMPLES {
                            return Err(face_error(
                                op,
                                face,
                                Some(next[0].midpoint(next[1])),
                                "the two guides have too many segments",
                            ));
                        }
                        samples.push(next);
                    }
                } else {
                    let s = a.midpoint(b);
                    if depth == 8 || samples.len() + pending.len() >= MAX_SAMPLES {
                        let [lower, upper] = pair(s);
                        return Err(face_error(
                            op,
                            face,
                            Some(lower.midpoint(upper)),
                            "paired guides create a crossed or folded ruling strip",
                        ));
                    }
                    pending.extend([(s, b, depth + 1), (a, s, depth + 1)]);
                }
            }
        }
        Ok(samples)
    }
}

fn remap_station(s: f64, from: usize, to: usize, anchors: &[[f64; 2]]) -> f64 {
    let i = anchors
        .partition_point(|a| a[from] < s)
        .clamp(1, anchors.len() - 1);
    let [a, b] = [anchors[i - 1], anchors[i]];
    if s == b[from] {
        b[to]
    } else {
        a[to] + (b[to] - a[to]) * ((s - a[from]) / (b[from] - a[from]))
    }
}

fn anchor_station(rail: &Polyline3, point: Point3, closed: bool, tolerance: f64) -> Option<f64> {
    if !point.is_finite() {
        return None;
    }
    let (s, _, distance) = rail.closest_point(point);
    if distance > tolerance {
        return None;
    }
    // Nearby candidates along one continuous rail interval are one witness.
    // A distant parameter in the same spatial neighborhood is a second branch.
    for (i, span) in rail.points().windows(2).enumerate() {
        let [a, b] = [span[0], span[1]];
        let d = b - a;
        let t = ((point - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
        if point.distance(a.lerp(b, t)) > tolerance {
            continue;
        }
        let candidate = rail.param_of_vertex(i).ok()? + d.length() * t;
        let mut gap = (s - candidate).abs();
        if closed {
            gap = gap.min((rail.length() - gap).abs());
        }
        if gap > 2.0 * tolerance {
            return None;
        }
    }
    Some(s)
}

fn aligned([lo0, hi0]: [Point3; 2], [lo1, hi1]: [Point3; 2]) -> bool {
    let (u, v) = (hi0 - lo0, hi1 - lo1);
    let Some(axis) = Unit3::new(u + v) else {
        return false;
    };
    let axis = axis.get();
    let transverse = |d: Vec3| d - axis * d.dot(axis);
    let between = lo1 - lo0;
    if transverse(between).dot(transverse(hi1 - hi0)) <= 0.0 {
        return false;
    }
    let cross = u.cross(v);
    let cross2 = cross.length_squared();
    if cross2 <= u.length_squared() * v.length_squared() * 1e-16
        || between.dot(cross).abs() > cross2.sqrt() * 1e-9
    {
        return true;
    }
    let t = between.cross(v).dot(cross) / cross2;
    let s = between.cross(u).dot(cross) / cross2;
    !((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&s))
}

fn verify_ruling(
    bvh: &Bvh<'_>,
    lower: Point3,
    upper: Point3,
    tolerance: f64,
) -> Result<(), Point3> {
    let hit = |point| {
        bvh.closest_point(point, tolerance)
            .filter(|hit| hit.distance <= tolerance)
            .ok_or(point)
    };
    let mut pending = vec![((lower, hit(lower)?), (upper, hit(upper)?), 0)];
    let mut probes = 0;
    while let Some(((a, h0), (b, h1), depth)) = pending.pop() {
        let h0: ClosestHit = h0;
        // Distance to one convex triangle is convex. For different
        // nearest triangles use the 1-Lipschitz mesh distance bound.
        if h0.triangle == h1.triangle
            || (h0.distance + h1.distance + a.distance(b)) * 0.5 <= tolerance
        {
            continue;
        }
        let mid = a.midpoint(b);
        if depth >= 20 || probes >= 4096 {
            return Err(mid);
        }
        let center = (mid, hit(mid)?);
        probes += 1;
        pending.extend([(center, (b, h1), depth + 1), ((a, h0), center, depth + 1)]);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn fit(
    pairs: &[[Point3; 2]],
    bvh: &Bvh<'_>,
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    opt: SwarfOptions,
    hint: Option<SurfaceHint>,
    face: Option<FaceId>,
) -> Result<Vec<Ruling>, PlanError> {
    let closed = pairs.first() == pairs.last();
    let mut result = Vec::with_capacity(pairs.len());
    let radius = opt.near_ruled_tolerance_mm;
    for (i, &[lower, upper]) in pairs.iter().enumerate() {
        env.cancellation.check(&job.op, super::Stage::Pattern)?;
        let mid = lower.midpoint(upper);
        let error = |p, message| face_error(&job.op, face, Some(p), message);
        let axis = Unit3::new(upper - lower)
            .ok_or_else(|| error(mid, "a ruling has zero or invalid length"))?;
        let length = lower.distance(upper);
        if !length.is_finite() {
            return Err(error(mid, "a ruling has an unrepresentable length"));
        }
        if let Some(previous) = i.checked_sub(1).map(|j| pairs[j])
            && !aligned(previous, [lower, upper])
        {
            return Err(error(
                mid,
                "paired guides create a crossed or folded ruling strip",
            ));
        }
        // Verify even an analytic hint against the mesh and its selected trim.
        if let Err(point) = verify_ruling(bvh, lower, upper, radius) {
            return Err(face_error(
                &job.op,
                face,
                Some(point),
                &format!(
                    "the ruling leaves the selected surface beyond the {radius:.4} mm near-ruled tolerance"
                ),
            ));
        }
        let hit = bvh
            .closest_point(mid, radius)
            .ok_or_else(|| error(mid, "the ruling has no contact on the selected surface"))?;
        let n = pairs.len() - 1;
        let before = if closed && i == 0 {
            n - 1
        } else {
            i.saturating_sub(1)
        };
        let after = if closed && i == n { 1 } else { (i + 1).min(n) };
        let across =
            pairs[after][0].midpoint(pairs[after][1]) - pairs[before][0].midpoint(pairs[before][1]);
        let normal = match hint {
            Some(SurfaceHint::Plane { normal, .. }) => normal.get(),
            Some(SurfaceHint::Cylinder {
                axis_point, axis, ..
            }) => {
                let d = mid - axis_point;
                d - axis.get() * d.dot(axis.get())
            }
            Some(SurfaceHint::Cone { apex, axis, .. }) => {
                let d = mid - apex;
                d - axis.get() * d.dot(axis.get())
            }
            _ => across.cross(axis.get()),
        };
        let normal = Unit3::new(normal - axis.get() * axis.get().dot(normal))
            .ok_or_else(|| error(mid, "the guides do not give a stable surface normal"))?;
        let normal = if normal.get().dot(hit.normal.get()) < 0.0 {
            -normal
        } else {
            normal
        };
        result.push(Ruling {
            lower,
            upper,
            axis,
            length,
            mid,
            normal,
            contact: hit.point,
            face: hit.face,
        });
    }
    Ok(result)
}

pub(super) fn tangent(rulings: &[Ruling], i: usize) -> Vec3 {
    rulings[(i + 1).min(rulings.len() - 1)].mid - rulings[i.saturating_sub(1)].mid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angular_seam_uses_the_actual_open_trim_gap() {
        let edges = [[0.0, 2.0], [2.0, 4.0], [4.0, TAU - 0.01]];
        let seam = open_round_seam(edges.into_iter()).unwrap();
        assert!((seam - (TAU - 0.005)).abs() < 1e-12);
        assert!(open_round_seam(edges.into_iter().chain([[TAU - 0.01, 0.0]])).is_none());
    }

    #[test]
    fn a_single_point_cannot_be_synchronized_to_a_closed_guide() {
        let op = OpId("test".into());
        let location = Point3::ZERO;
        let err = Rails::new(
            vec![location],
            vec![Point3::Z, Point3::X + Point3::Z, Point3::Z],
            &op,
            Some(FaceId(4)),
        )
        .err()
        .expect("single-point guide should fail");
        assert_eq!(err.location, Some(location));
        assert!(err.message.contains("face 4"));
    }

    #[test]
    fn pairs_use_length_and_correct_reversed_traversal() {
        let op = OpId("test".into());
        let rails = Rails::new(
            vec![Point3::ZERO, Point3::X, Point3::X * 4.0],
            vec![Point3::Z + Point3::X * 8.0, Point3::Z],
            &op,
            None,
        )
        .unwrap();
        let samples = rails.sample(&op, None, 2.0).unwrap();
        assert_eq!(samples.len(), 5);
        assert_eq!(samples[1], [Point3::X, Point3::Z + Point3::X * 2.0]);
        assert!(
            samples
                .windows(2)
                .all(|pair| (0..2).all(|i| pair[0][i].distance(pair[1][i]) <= 2.0))
        );
    }

    #[test]
    fn reversed_middle_of_one_rail_is_refused() {
        let op = OpId("test".into());
        let rails = Rails::new(
            vec![Point3::ZERO, Point3::X * 4.0],
            vec![
                Point3::Z,
                Point3::Z + Point3::X * 3.0,
                Point3::Z + Point3::X,
                Point3::Z + Point3::X * 4.0,
            ],
            &op,
            None,
        )
        .unwrap();
        let error = rails.sample(&op, None, 2.0).unwrap_err();
        assert!(error.message.contains("crossed or folded"));
        assert!(error.location.is_some());
    }

    #[test]
    fn physical_manual_stations_survive_closed_polyline_seam_changes() {
        let op = OpId("seam".into());
        let square = [
            Point3::ZERO,
            Point3::X * 4.,
            (Point3::X + Point3::Y) * 4.,
            Point3::Y * 4.,
        ];
        let guides = |shift: usize, height| {
            (0..=4)
                .map(|i| square[(i + shift) % 4] + Point3::Z * height)
                .collect()
        };
        let seam = SwarfStationPair {
            lower: Point3::X * 2.,
            upper: Point3::X * 2. + Point3::Z,
        };
        let corner = SwarfStationPair {
            lower: square[2],
            upper: square[2] + Point3::Z,
        };
        let sample = |lo, hi| {
            Rails::with_direction(guides(lo, 0.), guides(hi, 1.), &op, None, false)
                .unwrap()
                .sample_manual(&[seam, corner], &op, 0.5, 1e-6)
                .unwrap()
        };
        let starting = sample(0, 0);
        assert_eq!(starting, sample(1, 3));
        assert_eq!(starting.first(), Some(&[seam.lower, seam.upper]));
        assert_eq!(starting.first(), starting.last());
        assert!(starting.contains(&[corner.lower, corner.upper]));
    }

    #[test]
    fn crossed_manual_pairs_and_ambiguous_anchors_are_refused() {
        let op = OpId("pairs".into());
        let rails = Rails::with_direction(
            vec![Point3::ZERO, Point3::X * 40.],
            vec![Point3::Z, Point3::Z + Point3::X * 60.],
            &op,
            None,
            false,
        )
        .unwrap();
        let first = SwarfStationPair {
            lower: Point3::X * 10.,
            upper: Point3::Z + Point3::X * 30.,
        };
        let normalized = rails.sample(&op, None, 0.5).unwrap();
        assert!(normalized.contains(&[first.lower, Point3::Z + Point3::X * 15.]));
        let manual = rails.sample_manual(&[first], &op, 0.5, 1e-6).unwrap();
        assert!(manual.contains(&[first.lower, first.upper]));
        let crossed = SwarfStationPair {
            lower: Point3::X * 25.,
            upper: Point3::Z + Point3::X * 15.,
        };
        let err = rails
            .sample_manual(&[first, crossed], &op, 0.5, 1e-6)
            .unwrap_err();
        assert!(err.message.contains("advance on both"));
        let retraced =
            Polyline3::new(vec![Point3::ZERO, Point3::X, Point3::ZERO, Point3::Y]).unwrap();
        assert_eq!(
            anchor_station(&retraced, Point3::X * 0.5, false, 1e-6),
            None
        );
    }

    #[test]
    fn derived_rails_name_the_ambiguous_side() {
        let vertices = [
            Point3::ZERO,
            Point3::X,
            Point3::Z,
            Point3::Z + Point3::X,
            Point3::Z + Point3::X * 2.,
            Point3::Z + Point3::X * 3.,
        ];
        let edges = [[0, 1], [2, 3], [4, 5]];
        assert!(
            mesh_rails(&vertices, &edges, Unit3::Z)
                .unwrap_err()
                .contains("upper trim")
        );
    }
}
