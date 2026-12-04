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
const ANGLE_SAMPLES: usize = 144;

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

// Try to enter along the contour tangent from air. This only places a lead;
// the existing linker owns the axial arrival and transfer.
fn lead_from_air(
    path: &mut Path64,
    domain: &Paths64,
    live: &Paths64,
    radius: f64,
) -> Result<(), String> {
    let closed = path.first() == path.last();
    let blocked = Region::new(&offset(live, radius + WALL_MARGIN, EndType::Polygon));
    let candidates = if closed { path.len() - 1 } else { 1 };
    if closed && let Some(index) = (0..candidates).find(|&i| !blocked.contains(mm(path[i]))) {
        path.pop();
        path.rotate_left(index);
        path.push(path[0]);
        return Ok(());
    }
    for index in 0..candidates {
        let a = mm(path[index]);
        let tangent = direction(a, mm(path[index + 1]));
        let probe = scaled([
            a[0] - tangent[0] * radius * 2.0,
            a[1] - tangent[1] * radius * 2.0,
        ]);
        let ray = vec![path[index], probe];
        for piece in clip_open(&ray, domain)? {
            if piece.first() != Some(&path[index]) {
                continue;
            }
            let end = *piece.last().unwrap();
            if end == path[index] || blocked.contains(mm(end)) {
                continue;
            }
            if closed {
                path.pop();
                path.rotate_left(index);
                path.push(path[0]);
            }
            path.insert(0, end);
            return Ok(());
        }
    }
    Ok(())
}

fn sample_pass(path: &Path64, live: &Region, ring: &[Point], radius: f64, wall: bool) -> Pass {
    let mut points = vec![mm(path[0])];
    for edge in path.windows(2) {
        let (a, b) = (mm(edge[0]), mm(edge[1]));
        let count = (distance(a, b) / SAMPLE).ceil() as usize;
        points.extend((1..=count).map(|index| mix(a, b, index as f64 / count as f64)));
    }
    let mut engagement_rad = Vec::with_capacity(points.len());
    let mut radial_depth_mm = Vec::with_capacity(points.len());
    for (index, &p) in points.iter().enumerate() {
        let mut hit = 0;
        let mut rightmost: f64 = 1.0;
        let tangent = if index == 0 {
            direction(p, points[1])
        } else {
            direction(points[index - 1], p)
        };
        let right = [tangent[1], -tangent[0]];
        for &unit in ring {
            let q = [p[0] + radius * unit[0], p[1] + radius * unit[1]];
            let swept = index > 0 && distance(q, points[index - 1]) < radius - SAG;
            if !swept && live.contains(q) {
                hit += 1;
                rightmost = rightmost.min(dot(unit, right));
            }
        }
        engagement_rad.push(hit as f64 * TAU / ring.len() as f64);
        radial_depth_mm.push(radius * (1.0 - rightmost));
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
    fn add(&mut self, mut path: Path64, wall: bool) -> Result<(), String> {
        if path.len() < 2 {
            return Ok(());
        }
        let radius = self.level.tool_radius;
        let mut remaining = difference_64(&self.live, &sweep(&path, radius), FillRule::NonZero);
        if area_paths(&self.live) - area_paths(&remaining) < (SAG * GRID).powi(2) {
            return Ok(());
        }
        if self.passes.is_empty() || path.first() == path.last() {
            let original_len = path.len();
            lead_from_air(&mut path, &self.domain, &self.live, radius)?;
            if path.len() != original_len {
                remaining = difference_64(&self.live, &sweep(&path, radius), FillRule::NonZero);
            }
        }
        self.passes.push(sample_pass(
            &path,
            &Region::new(&self.live),
            &self.directions,
            radius,
            wall,
        ));
        self.live = remaining;
        Ok(())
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
                let angle = (i as f64 + 0.5) * TAU / ANGLE_SAMPLES as f64;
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
            flow.add(cut, band.wall)?;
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
