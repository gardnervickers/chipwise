use clipper2_rust::{
    ClipType, Clipper64, EndType, FillRule, JoinType, Path64, Paths64, Point64,
    PointInPolygonResult, area, area_paths, difference_64, inflate_paths_64, point_in_polygon,
    union_64, union_subjects_64,
};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

type Point = [f64; 2];
const GRID: f64 = 100_000.0;
const SAG: f64 = 0.008;
const WALL_MARGIN: f64 = 4.0 * SAG;
const SAMPLE: f64 = 0.40;
const ANGLE_SAMPLES: usize = 72;
const MIN_CHORD: f64 = 0.002;
const CONTACT_ON: usize = 2;
const CONTACT_OFF: usize = 0;

#[derive(Deserialize)]
pub struct Level {
    pub level: usize,
    pub tool_radius: f64,
    pub stepover: f64,
    pub max_engagement_rad: f64,
    pub section: Section,
}

#[derive(Deserialize)]
pub struct Section {
    removable_polylines: Vec<Vec<Point>>,
    protected_polylines: Vec<Vec<Point>>,
    centre_domain_polylines: Vec<Vec<Point>>,
    wall_offset_polylines: Vec<Vec<Point>>,
}

#[derive(Serialize)]
pub struct Pass {
    pub points: Vec<Point>,
    pub wall: bool,
    pub engagement_rad: Vec<f64>,
    pub radial_depth_mm: Vec<f64>,
}

#[derive(Serialize)]
pub struct Plan {
    pub passes: Vec<Pass>,
    pub engagement_aim_rad: f64,
    pub plan_wall_ms: f64,
    pub remaining_mm2: f64,
    pub reachable_remaining_mm2: f64,
    pub remaining_polylines: Vec<Vec<Point>>,
    pub bands: usize,
}

fn scaled(point: Point) -> Point64 {
    Point64::new(
        (point[0] * GRID).round() as i64,
        (point[1] * GRID).round() as i64,
    )
}

fn mm(point: Point64) -> Point {
    [point.x as f64 / GRID, point.y as f64 / GRID]
}

fn ring(points: &[Point]) -> Path64 {
    let mut path: Path64 = points.iter().copied().map(scaled).collect();
    path.dedup();
    if path.first() == path.last() {
        path.pop();
    }
    path
}

fn rings(points: &[Vec<Point>]) -> Paths64 {
    points.iter().map(|points| ring(points)).collect()
}

fn offset(paths: &Paths64, mm: f64, ends: EndType) -> Paths64 {
    inflate_paths_64(paths, mm * GRID, JoinType::Round, ends, 2.0, SAG * GRID)
}

fn mix(a: Point, b: Point, t: f64) -> Point {
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
}

fn distance(a: Point, b: Point) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn direction(a: Point, b: Point) -> Point {
    let length = distance(a, b);
    [(b[0] - a[0]) / length, (b[1] - a[1]) / length]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn near_segment(point: Point, a: Point, b: Point) -> f64 {
    let edge = sub(b, a);
    let t = (dot(sub(point, a), edge) / dot(edge, edge)).clamp(0.0, 1.0);
    distance(point, mix(a, b, t))
}

fn clip_open(source: &Path64, domain: &Paths64) -> Result<Paths64, String> {
    let mut clipper = Clipper64::new();
    clipper.add_open_subject(&vec![source.clone()]);
    clipper.add_clip(domain);
    let mut pieces = Vec::new();
    if !clipper.execute(
        ClipType::Intersection,
        FillRule::NonZero,
        &mut Vec::new(),
        Some(&mut pieces),
    ) {
        return Err("polygon open-path intersection failed".into());
    }
    // Clipper's open-path result has no winding guarantee. Recover the input
    // heading using a midpoint away from the integer-rounded endpoints.
    for piece in &mut pieces {
        piece.dedup();
        let Some(edge) = piece
            .windows(2)
            .max_by(|a, b| distance(mm(a[0]), mm(a[1])).total_cmp(&distance(mm(b[0]), mm(b[1]))))
        else {
            continue;
        };
        let midpoint = mix(mm(edge[0]), mm(edge[1]), 0.5);
        let nearest = source
            .windows(2)
            .filter(|e| e[0] != e[1])
            .min_by(|a, b| {
                near_segment(midpoint, mm(a[0]), mm(a[1])).total_cmp(&near_segment(
                    midpoint,
                    mm(b[0]),
                    mm(b[1]),
                ))
            })
            .expect("a clipped path has a source edge");
        if dot(
            sub(mm(edge[1]), mm(edge[0])),
            sub(mm(nearest[1]), mm(nearest[0])),
        ) < 0.0
        {
            piece.reverse();
        }
    }
    Ok(pieces)
}

fn cuttable_contours(rings: Paths64, domain: &Paths64) -> Result<Paths64, String> {
    let mut cuts = Vec::new();
    for mut source in rings {
        // Clipper outer rings are CCW. Reverse all boundaries so the material
        // that generated the offset is on the right, including at holes.
        source.reverse();
        source.push(source[0]);
        let mut pieces = clip_open(&source, domain)?;
        // The artificial seam may separate two otherwise continuous runs.
        if let Some(end) = pieces.iter().position(|p| p.last() == source.first())
            && let Some(start) = pieces.iter().position(|p| p.first() == source.first())
            && end != start
        {
            let tail = pieces.remove(start);
            let end = if end > start { end - 1 } else { end };
            pieces[end].extend(tail.into_iter().skip(1));
        }
        cuts.extend(pieces);
    }
    Ok(cuts)
}

struct Region(Vec<(Path64, [i64; 4], f64)>);

impl Region {
    fn new(paths: &Paths64) -> Self {
        Self(
            paths
                .iter()
                .filter(|path| path.len() >= 3)
                .map(|path| {
                    let first = path[0];
                    let mut bounds = [first.x, first.y, first.x, first.y];
                    for p in path {
                        bounds[0] = bounds[0].min(p.x);
                        bounds[1] = bounds[1].min(p.y);
                        bounds[2] = bounds[2].max(p.x);
                        bounds[3] = bounds[3].max(p.y);
                    }
                    (path.clone(), bounds, area(path).signum())
                })
                .collect(),
        )
    }

    fn contains(&self, point: Point) -> bool {
        let point = scaled(point);
        let mut winding = 0.0;
        for (path, [x0, y0, x1, y1], sign) in &self.0 {
            if point.x < *x0 || point.x > *x1 || point.y < *y0 || point.y > *y1 {
                continue;
            }
            match point_in_polygon(point, path) {
                PointInPolygonResult::IsOn => return true,
                PointInPolygonResult::IsInside => winding += sign,
                PointInPolygonResult::IsOutside => {}
            }
        }
        winding != 0.0
    }
}

fn sweep(path: &Path64, radius: f64) -> Paths64 {
    if path.first() == path.last() {
        offset(
            &vec![path[..path.len() - 1].to_vec()],
            radius,
            EndType::Joined,
        )
    } else {
        offset(&vec![path.clone()], radius, EndType::Round)
    }
}

fn sampled(path: &Path64) -> Path64 {
    let mut result = vec![path[0]];
    for edge in path.windows(2) {
        let (a, b) = (mm(edge[0]), mm(edge[1]));
        let count = (distance(a, b) / SAMPLE).ceil() as usize;
        result.extend((1..=count).map(|index| scaled(mix(a, b, index as f64 / count as f64))));
    }
    result
}

fn remove_short_chords(path: &mut Path64) {
    let mut write = 1;
    for read in 1..path.len() {
        if distance(mm(path[write - 1]), mm(path[read])) >= MIN_CHORD {
            path[write] = path[read];
            write += 1;
        } else if read + 1 == path.len()
            && write > 1
            && distance(mm(path[write - 2]), mm(path[read])) >= MIN_CHORD
        {
            path[write - 1] = path[read];
        }
    }
    path.truncate(write);
}

#[derive(Default)]
struct Contact {
    right: usize,
    left: usize,
    depth: f64,
}

impl Contact {
    fn total(&self) -> usize {
        self.right + self.left
    }
}

fn contact(live: &Region, directions: &[Point], p: Point, tangent: Point, radius: f64) -> Contact {
    let left = [-tangent[1], tangent[0]];
    let mut result = Contact::default();
    for &[x, y] in directions {
        let u = [x * tangent[0] + y * left[0], x * tangent[1] + y * left[1]];
        let q = [p[0] + radius * u[0], p[1] + radius * u[1]];
        if live.contains(q) {
            if y < 0.0 {
                result.right += 1;
            } else {
                result.left += 1;
            }
            result.depth = result.depth.max(radius * (1.0 - y.abs()));
        }
    }
    result
}

fn edge_contact(live: &Region, directions: &[Point], edge: &[Point64], radius: f64) -> Contact {
    let (a, b) = (mm(edge[0]), mm(edge[1]));
    contact(live, directions, mix(a, b, 0.5), direction(a, b), radius)
}

fn active_stretches(path: &Path64, live: &Region, directions: &[Point], radius: f64) -> Paths64 {
    let mut path = sampled(path);
    remove_short_chords(&mut path);
    let mut counts: Vec<_> = path
        .windows(2)
        .map(|edge| edge_contact(live, directions, edge, radius).total())
        .collect();
    // Put the seam of a cyclic contour in air so an active run crossing
    // the former seam is emitted once.
    if path.first() == path.last()
        && let Some(seam) = counts.iter().position(|&count| count <= CONTACT_OFF)
    {
        path.pop();
        path.rotate_left(seam);
        path.push(path[0]);
        counts.rotate_left(seam);
    }

    let mut result = Vec::new();
    let mut start = None;
    let mut last = 0;
    let mut gap = 0.0;
    let overlap = radius / 8.0;
    for (index, &count) in counts.iter().enumerate() {
        if count
            > if start.is_some() {
                CONTACT_OFF
            } else {
                CONTACT_ON
            }
        {
            start.get_or_insert(index);
            last = index + 1;
            gap = 0.0;
        } else if let Some(first) = start {
            gap += distance(mm(path[index]), mm(path[index + 1]));
            if gap > overlap {
                result.push(path[first..=last].to_vec());
                start = None;
            }
        }
    }
    if let Some(first) = start {
        result.push(path[first..=last].to_vec());
    }
    result
}

fn tangent_arc(p: Point, tangent: Point, size: f64, lead_in: bool) -> Path64 {
    let left = [-tangent[1], tangent[0]];
    let max_angle = TAU / 4.0;
    let chord_angle = 2.0 * (1.0 - SAG / size).acos();
    let steps = (max_angle / chord_angle).ceil().max(2.0) as usize;
    let mut result: Path64 = (0..=steps)
        .map(|i| {
            let angle = max_angle * i as f64 / steps as f64;
            let along = if lead_in { -1.0 } else { 1.0 } * size * angle.sin();
            let away = size * (1.0 - angle.cos());
            scaled([
                p[0] + tangent[0] * along + left[0] * away,
                p[1] + tangent[1] * along + left[1] * away,
            ])
        })
        .collect();
    if lead_in {
        result.reverse();
    }
    result
}

fn lead(
    path: &[Point64],
    domain: &Region,
    live: &Region,
    blocked: &Region,
    directions: &[Point],
    radius: f64,
    lead_in: bool,
) -> Option<Path64> {
    let edge = if lead_in {
        &path[..2]
    } else {
        &path[path.len() - 2..]
    };
    let at = if lead_in { mm(edge[0]) } else { mm(edge[1]) };
    let tangent = direction(mm(edge[0]), mm(edge[1]));
    if !blocked.contains(at) {
        return Some(Vec::new());
    }
    [0.45, 0.65, 0.90, 1.20]
        .into_iter()
        .map(|scale| tangent_arc(at, tangent, radius * scale, lead_in))
        .find(|arc| {
            let endpoint = if lead_in {
                arc[0]
            } else {
                *arc.last().unwrap()
            };
            !blocked.contains(mm(endpoint))
                && arc.iter().all(|&p| domain.contains(mm(p)))
                && arc.windows(2).all(|edge| {
                    let c = edge_contact(live, directions, edge, radius);
                    c.left <= c.right && c.total() <= directions.len() / 3
                })
        })
}

fn sample_pass(
    path: &Path64,
    live: &Region,
    directions: &[Point],
    radius: f64,
    wall: bool,
) -> Pass {
    let points: Vec<_> = path.iter().copied().map(mm).collect();
    let mut engagement_rad = vec![0.0];
    let mut radial_depth_mm = vec![0.0];
    for edge in path.windows(2) {
        let c = edge_contact(live, directions, edge, radius);
        engagement_rad.push(c.total() as f64 * (TAU / 2.0) / directions.len() as f64);
        radial_depth_mm.push(c.depth);
    }
    Pass {
        points,
        wall,
        engagement_rad,
        radial_depth_mm,
    }
}

struct Flow<'a> {
    level: &'a Level,
    domain: Paths64,
    live: Paths64,
    directions: Vec<Point>,
    passes: Vec<Pass>,
}

impl Flow<'_> {
    fn add(&mut self, path: Path64, wall: bool) {
        if path.len() < 2 {
            return;
        }
        let radius = self.level.tool_radius;
        let live = Region::new(&self.live);
        let stretches = active_stretches(&path, &live, &self.directions, radius);
        let domain = Region::new(&self.domain);
        for mut stretch in stretches {
            let live = Region::new(&self.live);
            let blocked = Region::new(&offset(&self.live, radius + WALL_MARGIN, EndType::Polygon));
            let side = stretch.windows(2).fold(0.0, |side, edge| {
                let c = edge_contact(&live, &self.directions, edge, radius);
                side + (c.right as f64 - c.left as f64) * distance(mm(edge[0]), mm(edge[1]))
            });
            if side < 0.0 {
                stretch.reverse();
            }
            if stretch.first() == stretch.last() {
                let mut indices: Vec<_> = (0..stretch.len() - 1).collect();
                indices.sort_by_key(|&index| {
                    edge_contact(&live, &self.directions, &stretch[index..=index + 1], radius)
                        .total()
                });
                if let Some((index, approach)) = indices.into_iter().find_map(|index| {
                    lead(
                        &stretch[index..=index + 1],
                        &domain,
                        &live,
                        &blocked,
                        &self.directions,
                        radius,
                        true,
                    )
                    .map(|approach| (index, approach))
                }) {
                    stretch.pop();
                    stretch.rotate_left(index);
                    stretch.push(stretch[0]);
                    if !approach.is_empty() {
                        stretch.splice(..1, approach);
                    }
                }
            } else if let Some(approach) = lead(
                &stretch,
                &domain,
                &live,
                &blocked,
                &self.directions,
                radius,
                true,
            ) && !approach.is_empty()
            {
                stretch.splice(..1, approach);
            }
            if let Some(departure) = lead(
                &stretch,
                &domain,
                &live,
                &blocked,
                &self.directions,
                radius,
                false,
            ) {
                stretch.extend(departure.into_iter().skip(1));
            }
            remove_short_chords(&mut stretch);
            if stretch.len() < 2 {
                continue;
            }
            let remaining = difference_64(&self.live, &sweep(&stretch, radius), FillRule::NonZero);
            if area_paths(&self.live) - area_paths(&remaining) < (SAG * GRID).powi(2) {
                continue;
            }
            self.passes
                .push(sample_pass(&stretch, &live, &self.directions, radius, wall));
            self.live = remaining;
        }
    }
}

struct Band {
    front: Paths64,
    wall: bool,
}

fn next_band(solid: &Paths64, wall: &Paths64, radius: f64, step: f64) -> Band {
    let front = |advance| offset(solid, radius - advance, EndType::Polygon);
    if wall.is_empty() {
        return Band {
            front: front(step),
            wall: false,
        };
    }

    let max_last = 1.25 * step;
    let min_strip = radius / 4.0;
    let fits = |advance| {
        let outside = difference_64(&front(advance), wall, FillRule::NonZero);
        area_paths(&outside) <= (SAG * GRID).powi(2)
    };
    if fits(max_last) {
        return Band {
            front: Vec::new(),
            wall: true,
        };
    }
    // Look ahead a band so an even split can move the preceding pass when
    // splitting only the last nominal remainder would create a thin strip.
    if fits(3.0 * max_last) {
        let mut lo = max_last;
        let mut hi = 3.0 * max_last;
        while hi - lo > SAG {
            let mid = (lo + hi) / 2.0;
            if fits(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let count = (hi / max_last).ceil();
        let width = hi / count;
        if width >= min_strip {
            return Band {
                front: front(width),
                wall: false,
            };
        }
    }
    Band {
        front: front(step),
        wall: false,
    }
}

pub fn plan(level: &Level) -> Result<Plan, String> {
    let started = std::time::Instant::now();
    let radius = level.tool_radius;
    let aim = level.max_engagement_rad;
    let step = level.stepover.min(radius * (1.0 - aim.cos()));
    if !radius.is_finite() || !aim.is_finite() || !(0.0..TAU / 2.0).contains(&aim) || step <= SAG {
        return Err("invalid radius, stepover or engagement".into());
    }
    let section = &level.section;
    let domain = offset(
        &rings(&section.centre_domain_polylines),
        -WALL_MARGIN,
        EndType::Polygon,
    );
    let mut flow = Flow {
        level,
        domain,
        live: union_subjects_64(&rings(&section.removable_polylines), FillRule::NonZero),
        directions: (0..ANGLE_SAMPLES)
            .map(|i| {
                let angle = ((i as f64 + 0.5) / ANGLE_SAMPLES as f64 - 0.5) * TAU / 2.0;
                [angle.cos(), angle.sin()]
            })
            .collect(),
        passes: Vec::new(),
    };

    // The inaccessible solid remains in the front geometry even after
    // neighbouring removable stock has been swept.
    // Removable excludes air already open at this level. Using the blank
    // complement here would incorrectly turn that air back into solid.
    let protected = union_subjects_64(&rings(&section.protected_polylines), FillRule::NonZero);
    let wall = offset(
        &rings(&section.wall_offset_polylines),
        2.0 * WALL_MARGIN,
        EndType::Polygon,
    );
    let mut bands = 0;
    loop {
        let solid = union_64(&flow.live, &protected, FillRule::NonZero);
        let band = next_band(&solid, &wall, radius, step);
        let envelope = union_64(&band.front, &wall, FillRule::NonZero);
        // Closing the envelope rounds re-entrant joins on the cleared side.
        // Keep the original envelope wherever the sampled arc falls inside it.
        let blend = step / 2.0;
        let round = offset(
            &offset(&envelope, blend, EndType::Polygon),
            -blend,
            EndType::Polygon,
        );
        let frontier = union_64(&envelope, &round, FillRule::NonZero);
        let before = flow.passes.len();
        for cut in cuttable_contours(frontier, &flow.domain)? {
            flow.add(cut, band.wall);
        }
        if flow.passes.len() == before || band.wall {
            break;
        }
        bands += 1;
        if bands == 256 {
            return Err("flow reached the band limit without exhausting the open front".into());
        }
    }
    let reach = offset(&flow.domain, radius, EndType::Polygon);
    let reachable_remaining_mm2 = area_paths(&clipper2_rust::intersect_64(
        &flow.live,
        &reach,
        FillRule::NonZero,
    )) / GRID.powi(2);

    Ok(Plan {
        remaining_mm2: area_paths(&flow.live) / GRID.powi(2),
        reachable_remaining_mm2,
        remaining_polylines: flow
            .live
            .iter()
            .map(|p| p.iter().copied().map(mm).collect())
            .collect(),
        passes: flow.passes,
        engagement_aim_rad: aim,
        plan_wall_ms: started.elapsed().as_secs_f64() * 1000.0,
        bands,
    })
}
