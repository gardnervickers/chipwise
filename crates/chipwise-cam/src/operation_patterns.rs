//! Facing and flat-finishing paths. Explicit patterns lower to camlib Trace,
//! so the normal motion, fixture, stock and post checks still apply.
use crate::operation_settings::Settings;
use camlib::{
    Point,
    planar::{Boolean, Boundary, Component, ConstructionOptions, PlanarRegion, PreparedConstruction},
    roughing::PreparedRoughingTarget,
    surface::SurfaceMesh,
    trace::{TracePath, TraceSegment},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

mod fixture_paths;
pub(crate) use fixture_paths::{clip_fixture_paths, clip_fixture_paths_with_indices};

const MAX_PATHS: usize = 8_192;
const MAX_SEGMENTS: usize = 100_000;
const MAX_EDGE_TESTS: usize = 20_000_000;
const CHORD_ERROR: f64 = 0.002;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pattern {
    Rows,
    Offset,
}

struct PatternSettings {
    pattern: Pattern,
    angle_deg: f64,
    alternate: bool,
    climb: bool,
}

impl PatternSettings {
    fn read(params: &Value, facing: bool) -> Result<Self, String> {
        let pattern = params
            .get("pattern")
            .map(|value| value.as_str().unwrap_or(""))
            .unwrap_or(if facing { "zigzag" } else { "parallel" });
        let zigzag = pattern == "zigzag";
        let pattern = match pattern {
            "parallel" | "zigzag" => Pattern::Rows,
            "offset" => Pattern::Offset,
            _ => return Err("pattern must be parallel, zigzag or offset".into()),
        };
        let alternate = match params.get("linking") {
            None => zigzag,
            Some(value) if value == "one-way" => false,
            Some(value) if value == "zigzag" => true,
            _ => return Err("linking must be one-way or zigzag".into()),
        };
        let climb = match params.get("cut_direction") {
            None => true,
            Some(value) if value == "climb" => true,
            Some(value) if value == "conventional" => false,
            _ => return Err("cut_direction must be climb or conventional".into()),
        };
        let angle_deg = params
            .get("pass_angle_deg")
            .map_or(Ok(0.), |value| {
                value
                    .as_f64()
                    .filter(|angle| angle.is_finite())
                    .ok_or("pass_angle_deg must be finite")
            })?
            .rem_euclid(360.);
        Ok(Self {
            pattern,
            angle_deg,
            alternate,
            climb,
        })
    }

    fn frame(&self) -> ScanFrame {
        let (mut sin, mut cos) = self.angle_deg.to_radians().sin_cos();
        // Keep axis-aligned cuts exactly axis-aligned in the post.
        if sin.abs() < 1e-12 {
            sin = 0.;
        }
        if cos.abs() < 1e-12 {
            cos = 0.;
        }
        ScanFrame { sin, cos }
    }
}

#[derive(Clone, Copy)]
struct ScanFrame {
    sin: f64,
    cos: f64,
}

impl ScanFrame {
    fn scan(self, [x, y]: Point) -> Point {
        [x * self.cos + y * self.sin, -x * self.sin + y * self.cos]
    }

    fn work(self, [u, v]: Point) -> Point {
        [u * self.cos - v * self.sin, u * self.sin + v * self.cos]
    }
}

fn number(value: &Value, key: &str) -> Result<f64, String> {
    value[key]
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("missing finite {key}"))
}

fn bounds(points: impl IntoIterator<Item = Point>) -> Result<(Point, Point), String> {
    let mut points = points.into_iter();
    let first = points.next().ok_or("empty machining region")?;
    Ok(points.fold((first, first), |(lo, hi), point| {
        (
            std::array::from_fn(|i| lo[i].min(point[i])),
            std::array::from_fn(|i| hi[i].max(point[i])),
        )
    }))
}

fn line_path(a: Point, b: Point) -> TracePath {
    TracePath {
        start_mm: a,
        segments: vec![TraceSegment::Line { end_mm: b }],
    }
}

fn row_count(span: f64, pitch: f64) -> Result<usize, String> {
    let rows = (span / pitch).ceil().max(1.);
    if rows > MAX_PATHS as f64 - 1. {
        return Err("pattern exceeds the checked pass limit".into());
    }
    Ok(rows as usize + 1)
}

fn rectangle(lo: Point, hi: Point, clockwise: bool) -> [Point; 4] {
    let corners = [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]];
    if clockwise {
        [corners[0], corners[3], corners[2], corners[1]]
    } else {
        corners
    }
}

fn face_paths(
    stock: &Value,
    settings: &PatternSettings,
    stepover: f64,
    radius: f64,
    entry_gap: f64,
    overlap: f64,
) -> Result<Vec<TracePath>, String> {
    let frame = settings.frame();
    let xy = |name: &str| -> Result<Point, String> {
        Ok([
            stock[name][0].as_f64().ok_or("missing stock X")?,
            stock[name][1].as_f64().ok_or("missing stock Y")?,
        ])
    };
    let (lo, hi) = bounds(
        rectangle(xy("min")?, xy("max")?, false)
            .into_iter()
            .map(|point| frame.scan(point)),
    )?;
    let entry = radius + entry_gap;
    if settings.pattern == Pattern::Offset {
        // The tool enters and leaves each depth outside the original stock.
        // Each one-way loop starts outside and feeds in along the lead of
        // the preceding loop. Zigzag loops can connect at cutting height.
        let (mut lo, mut hi) = (lo.map(|v| v - entry), hi.map(|v| v + entry));
        let entry = frame.work(lo);
        let mut paths = Vec::<TracePath>::new();
        let pitch = stepover.min(radius);
        let loops = row_count((hi[0] - lo[0]).min(hi[1] - lo[1]) / 2., pitch)?;
        for index in 0..loops {
            let reverse = settings.climb ^ (settings.alternate && index % 2 == 1);
            let [start, a, b, c] = rectangle(lo, hi, reverse);
            let path = if settings.alternate && index > 0 {
                paths.last_mut().expect("previous offset loop")
            } else {
                paths.push(TracePath {
                    start_mm: entry,
                    segments: Vec::new(),
                });
                paths.last_mut().expect("new offset loop")
            };
            if index > 0 {
                path.segments.push(TraceSegment::Line {
                    end_mm: frame.work(start),
                });
            }
            for point in [a, b, c, start] {
                path.segments.push(TraceSegment::Line {
                    end_mm: frame.work(point),
                });
            }
            if (hi[0] - lo[0]).min(hi[1] - lo[1]) <= 2. * pitch {
                break;
            }
            lo = lo.map(|v| v + pitch);
            hi = hi.map(|v| v - pitch);
        }
        return Ok(paths);
    }
    let start_u = lo[0] - entry;
    let end_u = hi[0] + entry;
    let (start_v, end_v) = (lo[1] + radius - overlap, hi[1] - radius + overlap);
    let (start_v, end_v) = if settings.climb {
        (end_v, start_v)
    } else {
        (start_v, end_v)
    };
    let rows = (hi[1] - lo[1] > 2. * (radius - overlap))
        .then(|| row_count((end_v - start_v).abs(), stepover))
        .transpose()?
        .unwrap_or(1);
    let mut paths: Vec<TracePath> = Vec::new();
    for row in 0..rows {
        let v = if rows == 1 {
            (lo[1] + hi[1]) / 2.
        } else {
            start_v + (end_v - start_v) * row as f64 / (rows - 1) as f64
        };
        let (a, b) = if settings.alternate && row % 2 == 1 {
            (end_u, start_u)
        } else {
            (start_u, end_u)
        };
        let (a, b) = (frame.work([a, v]), frame.work([b, v]));
        if settings.alternate
            && let Some(path) = paths.last_mut()
        {
            // Both endpoints are wholly outside the blank even at arbitrary
            // angles. This connecting feed never enters stock.
            path.segments.extend([
                TraceSegment::Line { end_mm: a },
                TraceSegment::Line { end_mm: b },
            ]);
        } else {
            paths.push(line_path(a, b));
        }
    }
    Ok(paths)
}

#[derive(Clone, Deserialize)]
struct FlatLevel {
    z: f64,
    triangles: Vec<[[f64; 3]; 3]>,
}

fn flat_level(geometry: &Value) -> Result<FlatLevel, String> {
    let levels: Vec<FlatLevel> = serde_json::from_value(geometry["flat_levels"].clone())
        .map_err(|e| format!("flat levels: {e}"))?;
    let [level] = <[FlatLevel; 1]>::try_from(levels)
        .map_err(|_| "a patterned flat finish needs one horizontal level")?;
    Ok(level)
}

/// Use the same protected tool-center region as pattern lowering when
/// selecting a finishing cutter. A nominal width or depth check alone can
/// miss a narrow opening between higher walls.
pub(crate) fn tool_fits_flat(geometry: &Value, tool: &Value) -> Result<(), String> {
    let (level, surface) = flat_source(geometry)?;
    let region = cutter_centers(geometry, tool, level, surface)?;
    if region.components.is_empty() {
        return Err("end mill leaves no reachable flat-finish cuts".into());
    }
    Ok(())
}

fn flat_source(geometry: &Value) -> Result<(FlatLevel, SurfaceMesh), String> {
    let level = flat_level(geometry)?;
    let surface = serde_json::from_value(crate::job::surface(geometry)?)
        .map_err(|e| format!("flat surface: {e}"))?;
    Ok((level, surface))
}

fn cutter_centers(
    geometry: &Value,
    tool: &Value,
    level: FlatLevel,
    surface: SurfaceMesh,
) -> Result<PlanarRegion, String> {
    let depth = level.z;
    flat_region(
        level,
        surface,
        depth,
        number(tool, "diameter")? / 2.,
        ConstructionOptions::default(),
        geometry["selected_flat_faces"] == true,
    )
}

fn offset_floor_coverage(
    mut region: PlanarRegion,
    distance: f64,
    options: ConstructionOptions,
) -> Result<PreparedConstruction, String> {
    // These boundaries are derived from a tessellated mesh. Use the same
    // bounded integer offset as camlib's mesh roughing stock domain.
    region.source["adapter"] = json!("mesh_roughing_stock_domain");
    region.prepare(options)?.offset_prepared(distance)
}

/// Keep smaller-cutter centers whose sweep can extend materially beyond the
/// large cutter's floor coverage. Avoid a second pass along straight walls.
pub(crate) fn floor_rest_region(
    geometry: &Value,
    large: &Value,
    small: &Value,
) -> Result<Option<PlanarRegion>, String> {
    let options = ConstructionOptions::default();
    let radius_difference = (number(large, "diameter")? - number(small, "diameter")?) / 2.;
    let tolerance = 0.03;
    if radius_difference <= tolerance {
        return Ok(None);
    }
    let (level, surface) = flat_source(geometry)?;
    let main = cutter_centers(geometry, large, level.clone(), surface.clone())?;
    let reachable = offset_floor_coverage(main, -(radius_difference + tolerance), options)?;
    let small = cutter_centers(geometry, small, level, surface)?;
    // Retain a small centerline margin for the cutter that will run the path.
    let small = offset_floor_coverage(small, 0.001, options)?;
    let rest = small
        .region()
        .boolean_prepared(reachable.region(), Boolean::Difference)?;
    let (region, prepared) = rest.into_parts();
    let significant = prepared.summary().area_mm2 > tolerance * tolerance;
    Ok(significant.then_some(region.region))
}

fn shadow(
    surface: SurfaceMesh,
    z: f64,
    options: ConstructionOptions,
) -> Result<PlanarRegion, String> {
    let cancel = AtomicBool::new(false);
    PreparedRoughingTarget::prepare(surface, options.tolerance_mm, &cancel)?
        .shadow(z, 0., &mut 0, &cancel)
        .map(|shadow| shadow.region)
}

fn flat_region(
    level: FlatLevel,
    surface: SurfaceMesh,
    depth: f64,
    radius: f64,
    options: ConstructionOptions,
    strict: bool,
) -> Result<PlanarRegion, String> {
    let tolerance = options.tolerance_mm;
    if level.triangles.is_empty()
        || level
            .triangles
            .iter()
            .flatten()
            .any(|p| (p[2] - level.z).abs() > tolerance)
    {
        return Err("flat finish needs a horizontal face at the declared level".into());
    }
    let target = shadow(
        SurfaceMesh {
            triangles: level.triangles.into(),
            surface_error_mm: 0.,
            ..surface.clone()
        },
        level.z,
        options,
    )?;
    let mut target = target.prepare(options)?;
    if strict {
        // Keep the entire cutter footprint on the selected coplanar faces.
        // Automatic finishing can still run a cutter to the edge of an open floor.
        let reserve = radius + target.definition().boundary_error_mm + surface.surface_error_mm;
        target = target.offset_prepared(reserve)?.into_parts().1;
        if target.definition().components.is_empty() {
            return Err("cutter footprint cannot fit inside the selected flat faces".into());
        }
    }
    let highest = surface
        .triangles
        .iter()
        .flatten()
        .map(|p| p[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let safe = if highest <= depth + tolerance {
        target
    } else {
        // Protect walls and islands above the selected surface. A descending
        // exterior wall ends at the floor and provides clearance for overhang.
        let obstacles: Vec<_> = surface
            .triangles
            .iter()
            .copied()
            .filter(|triangle| triangle.iter().any(|point| point[2] > depth + tolerance))
            .collect();
        let solid = shadow(
            SurfaceMesh {
                triangles: obstacles.into(),
                ..surface
            },
            depth,
            options,
        )?;
        if solid.components.is_empty() {
            target
        } else {
            let grown = solid
                .prepare(options)?
                .offset_prepared(-radius - solid.boundary_error_mm - 0.01)?;
            target
                .boolean_prepared(grown.region(), Boolean::Difference)?
                .into_parts()
                .1
        }
    };
    // Leave a centerline reserve for finite-precision Boolean/offset output,
    // chordal scan boundaries and posted coordinates.
    let error = safe.definition().boundary_error_mm + 2. * CHORD_ERROR;
    Ok(safe.offset(error)?.region)
}

fn line_chords(boundary: &Boundary, frame: ScanFrame) -> Result<Vec<Point>, String> {
    let mut polygon = Vec::new();
    for (&[ax, ay, bulge], &[bx, by, _]) in boundary
        .vertices
        .iter()
        .zip(boundary.vertices.iter().cycle().skip(1))
    {
        polygon.push(frame.scan([ax, ay]));
        if bulge == 0. {
            continue;
        }
        let (center, sweep) = arc([ax, ay], [bx, by], bulge);
        let radius = (ax - center[0]).hypot(ay - center[1]);
        let start = (ay - center[1]).atan2(ax - center[0]);
        let chord_angle = 2. * (1. - CHORD_ERROR / radius).max(-1.).acos();
        let count = (sweep.abs() / chord_angle).ceil().max(1.);
        if count > MAX_SEGMENTS as f64 || polygon.len() + count as usize > MAX_SEGMENTS {
            return Err("pattern exceeds the checked boundary-segment limit".into());
        }
        for i in 1..count as usize {
            let angle = start + sweep * i as f64 / count;
            polygon.push(frame.scan([
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]));
        }
    }
    Ok(polygon)
}

fn row_intervals(
    polygons: &[Vec<Point>],
    y: f64,
    project: impl Fn(Point) -> Point,
) -> Result<Vec<[f64; 2]>, String> {
    let mut crossings = Vec::new();
    for polygon in polygons {
        for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            let [ax, ay] = project(a);
            let [bx, by] = project(b);
            if (ay > y) != (by > y) {
                crossings.push(ax + (bx - ax) * (y - ay) / (by - ay));
            }
        }
    }
    crossings.sort_unstable_by(f64::total_cmp);
    if crossings.len() % 2 != 0 {
        return Err("flat pattern could not intersect a closed machining region".into());
    }
    Ok(crossings
        .chunks_exact(2)
        .map(|pair| [pair[0], pair[1]])
        .collect())
}

fn alternating_link(polygons: &[Vec<Point>], start: Point, end: Point) -> Result<bool, String> {
    let delta = [end[0] - start[0], end[1] - start[1]];
    let length = delta[0].hypot(delta[1]);
    if length <= 0.001 {
        return Ok(false);
    }
    let frame = ScanFrame {
        cos: delta[0] / length,
        sin: delta[1] / length,
    };
    let [a, y] = frame.scan(start);
    let [b, _] = frame.scan(end);
    Ok(row_intervals(polygons, y, |p| frame.scan(p))?
        .iter()
        .any(|[lo, hi]| *lo <= a + 1e-7 && *hi >= b - 1e-7))
}

fn flat_rows(
    region: &PlanarRegion,
    stepover: f64,
    settings: &PatternSettings,
) -> Result<Vec<TracePath>, String> {
    let frame = settings.frame();
    let polygons = loops(region)
        .map(|boundary| line_chords(boundary, frame))
        .collect::<Result<Vec<_>, _>>()?;
    let (lo, hi) = bounds(polygons.iter().flatten().copied())?;
    let rows = row_count(hi[1] - lo[1], stepover)?;
    let pitch = (hi[1] - lo[1]) / rows as f64;
    let edges = polygons.iter().map(Vec::len).sum::<usize>();
    let mut work = 0usize;
    let mut paths: Vec<TracePath> = Vec::new();
    let mut previous = None;
    for row in 0..rows {
        work = check_scan_work(work, edges)?;
        let v = if settings.climb {
            hi[1] - pitch * (row as f64 + 0.5)
        } else {
            lo[1] + pitch * (row as f64 + 0.5)
        };
        let mut intervals = row_intervals(&polygons, v, |p| p)?;
        let reverse = settings.alternate && row % 2 == 1;
        if reverse {
            intervals.reverse();
        }
        for [a, b] in intervals {
            if b - a <= 0.001 {
                continue;
            }
            let (a, b) = if reverse { (b, a) } else { (a, b) };
            let (a, b) = ([a, v], [b, v]);
            let link = if settings.alternate
                && let Some(end) = previous
            {
                work = check_scan_work(work, edges)?;
                alternating_link(&polygons, end, a)?
            } else {
                false
            };
            if link {
                paths.last_mut().expect("previous path").segments.extend([
                    TraceSegment::Line {
                        end_mm: frame.work(a),
                    },
                    TraceSegment::Line {
                        end_mm: frame.work(b),
                    },
                ]);
            } else {
                paths.push(line_path(frame.work(a), frame.work(b)));
            }
            previous = Some(b);
        }
        if paths.len() > MAX_PATHS {
            return Err("flat pattern exceeds the checked pass limit".into());
        }
    }
    Ok(paths)
}

fn check_scan_work(work: usize, edges: usize) -> Result<usize, String> {
    work.checked_add(edges)
        .filter(|total| *total <= MAX_EDGE_TESTS)
        .ok_or_else(|| "flat pattern exceeds the checked intersection limit".into())
}

fn loops(region: &PlanarRegion) -> impl Iterator<Item = &Boundary> {
    region
        .components
        .iter()
        .flat_map(|Component { outer, holes }| std::iter::once(outer).chain(holes))
}

fn arc(a: Point, b: Point, bulge: f64) -> (Point, f64) {
    let offset = (1. - bulge * bulge) / (4. * bulge);
    (
        [
            (a[0] + b[0]) / 2. - (b[1] - a[1]) * offset,
            (a[1] + b[1]) / 2. + (b[0] - a[0]) * offset,
        ],
        4. * bulge.atan(),
    )
}

fn ring_path(
    boundary: &Boundary,
    reverse: bool,
    tolerance: f64,
    prefer_long_entry: bool,
) -> Option<TracePath> {
    let n = boundary.vertices.len();
    let length = |[x, y]: Point, [a, b]: Point| (x - a).hypot(y - b);
    let first = if prefer_long_entry {
        // Keep the contour and winding, but start on a long stroke. A seam
        // formed by many tiny edges can exhaust the checked ramp's move
        // budget before it descends to the floor.
        let index = (0..n)
            .max_by(|&a, &b| {
                let chord = |i| {
                    let [x, y, _] = boundary.vertices[i];
                    let [u, v, _] = boundary.vertices[(i + 1) % n];
                    length([x, y], [u, v])
                };
                chord(a).total_cmp(&chord(b))
            })
            .unwrap_or(0);
        (index + usize::from(reverse)) % n
    } else {
        0
    };
    let vertex = |step| {
        if reverse {
            (first + n - step) % n
        } else {
            (first + step) % n
        }
    };
    let [x, y, _] = boundary.vertices[first];
    let mut path = TracePath {
        start_mm: [x, y],
        segments: Vec::with_capacity(boundary.vertices.len()),
    };
    if boundary.vertices.iter().all(|vertex| vertex[2] == 0.) {
        // Integer offsets and differences can leave edges shorter than the
        // trace planner's motion guard. Merge adjacent vertices within that
        // guard and keep a single exact closure.
        let guard = 16. * tolerance;
        let mut previous = path.start_mm;
        for step in 1..n {
            let [x, y, _] = boundary.vertices[vertex(step)];
            let end = [x, y];
            if length(end, previous) > guard && length(end, path.start_mm) > guard {
                path.segments.push(TraceSegment::Line { end_mm: end });
                previous = end;
            }
        }
        if path.segments.len() < 2 {
            return None;
        }
        path.segments.push(TraceSegment::Line { end_mm: path.start_mm });
        return Some(path);
    }
    for i in 0..n {
        let (a, b) = (vertex(i), vertex(i + 1));
        let [ax, ay, aw] = boundary.vertices[a];
        let [bx, by, bw] = boundary.vertices[b];
        let bulge = if reverse { -bw } else { aw };
        if bulge == 0. {
            path.segments.push(TraceSegment::Line { end_mm: [bx, by] });
        } else {
            let (center_mm, sweep_rad) = arc([ax, ay], [bx, by], bulge);
            path.segments.push(TraceSegment::Arc {
                center_mm,
                sweep_rad,
            });
        }
    }
    Some(path)
}

fn flat_offset(
    region: &PlanarRegion,
    stepover: f64,
    settings: &PatternSettings,
    options: ConstructionOptions,
    require_original_boundaries: bool,
) -> Result<Vec<TracePath>, String> {
    let base = region.prepare(options)?;
    let mut paths = Vec::new();
    for pass in 0..MAX_PATHS {
        let offset = base.offset_prepared(pass as f64 * stepover)?;
        if pass == 0
            && require_original_boundaries
            && offset.region().definition().components != region.components
        {
            return Err(
                "offset construction altered the original protected floor boundaries".into(),
            );
        }
        if offset.region().definition().components.is_empty() {
            return Ok(paths);
        }
        let reverse = settings.climb ^ (settings.alternate && pass % 2 == 1);
        paths.extend(
            loops(offset.region().definition())
                .filter_map(|boundary| ring_path(boundary, reverse, options.tolerance_mm, false)),
        );
        if paths.len() > MAX_PATHS {
            break;
        }
    }
    Err("offset finish exceeds the checked pass limit".into())
}

/// Trigger a comparison only on repeated one-way cuts no longer than two diameters.
fn short_rows(paths: &[TracePath], radius: f64) -> bool {
    paths.len() >= 4
        && paths.iter().all(|p| {
            matches!(p.segments.as_slice(), [TraceSegment::Line { end_mm }]
            if (end_mm[0] - p.start_mm[0]).hypot(end_mm[1] - p.start_mm[1]) <= 4. * radius)
        })
}

fn finish_feed_minutes(paths: &[TracePath], built: &Value, depth: f64) -> Result<f64, String> {
    let feed = number(built, "feed_mm_min")?;
    let plunge = number(built, "plunge_mm_min")?;
    let tolerance = number(built, "tolerance_mm")?;
    let plunge_distance = (number(built, "feed_z_mm")? - depth).max(0.);
    let mut minutes = paths.len() as f64 * plunge_distance / plunge;
    for path in paths {
        let mut at = path.start_mm;
        for segment in &path.segments {
            let curve = fixture_paths::trace_curve(at, segment, depth);
            let [x, y, _] = curve.end();
            minutes += curve.prepare(tolerance)?.length_mm() / feed;
            at = [x, y];
        }
    }
    Ok(minutes)
}

fn trace(
    built: &mut Value,
    paths: Vec<TracePath>,
    top: f64,
    depth: f64,
    stepdown: f64,
) -> Result<(), String> {
    let segments = paths.iter().map(|path| path.segments.len()).sum::<usize>();
    if paths.is_empty() {
        return Err("pattern leaves no reachable cuts on the target".into());
    }
    if segments > MAX_SEGMENTS {
        return Err("pattern exceeds the checked motion limit".into());
    }
    let mut out = json!({
        "kind": "trace",
        "paths": paths,
        "top_z_mm": top,
        "depth_z_mm": depth,
        "stepdown_mm": stepdown,
    });
    for key in [
        "id",
        "tool",
        "clearance_z_mm",
        "feed_mm_min",
        "plunge_mm_min",
        "tolerance_mm",
        "spindle_rpm",
        "work_offset",
        "tool_number",
        "length_register",
        "coolant",
        "retract_z_mm",
        "feed_z_mm",
        "limits",
    ] {
        if let Some(value) = built.get(key) {
            out[key] = value.clone();
        }
    }
    *built = out;
    Ok(())
}

pub(crate) fn lower(
    built: &mut Value,
    geometry: &Value,
    setup: &Value,
    tool: &Value,
    parameters: &mut Settings,
    allow_auto_pattern: bool,
) -> Result<bool, String> {
    let facing = built["kind"] == "facing";
    if !facing && built["kind"] != "flat" {
        return Ok(false);
    }
    let settings = PatternSettings::read(&parameters.values, facing)?;
    let stock = &setup["stock"];
    let top = stock["max"][2].as_f64().ok_or("stock has no top")?;
    let radius = number(tool, "diameter")? / 2.;
    let stepover = number(built, "stepover_mm")?;
    if !(0.0002..(2. * radius)).contains(&stepover) {
        return Err("stepover must be positive and less than the cutter diameter".into());
    }
    if facing {
        if settings.pattern == Pattern::Rows && settings.angle_deg == 0. && settings.alternate {
            // Preserve the native facing planner, including its stock-edge
            // entry and its restricted-stock geometry with fixture limits.
            built["reverse"] = json!(settings.climb);
            return Ok(false);
        }
        let overlap = built["edge_overlap_mm"].as_f64().unwrap_or(radius / 5.);
        if !(0. ..radius).contains(&overlap) {
            return Err(
                "facing overlap must be nonnegative and less than the cutter radius".into(),
            );
        }
        let paths = face_paths(
            stock,
            &settings,
            stepover,
            radius,
            number(built, "entry_air_gap_mm")?,
            overlap,
        )?;
        let depth = number(built, "floor_z_mm")?;
        let stepdown = number(built, "stepdown_mm")?;
        let (paths, restricted) = clip_fixture_paths(paths, built, depth, radius)?;
        trace(built, paths, top, depth, stepdown)?;
        return Ok(restricted);
    }
    let level = flat_level(geometry)?;
    let depth = level.z + built["stock_to_leave_mm"].as_f64().unwrap_or(0.);
    if depth >= top {
        return Err("flat finish level has no stock above it in this setup".into());
    }
    let surface = serde_json::from_value(built["surface"].clone())
        .map_err(|e| format!("flat surface: {e}"))?;
    let options = ConstructionOptions {
        tolerance_mm: number(built, "tolerance_mm")?,
    };
    let region = if let Some(rest) = geometry.get("floor_rest_region") {
        serde_json::from_value(rest.clone())
            .map_err(|e| format!("invalid floor rest region: {e}"))?
    } else {
        flat_region(
            level,
            surface,
            depth,
            radius,
            options,
            geometry["selected_flat_faces"] == true,
        )?
    };
    let mut paths = match settings.pattern {
        Pattern::Rows => flat_rows(&region, stepover, &settings)?,
        Pattern::Offset => flat_offset(&region, stepover, &settings, options, false)?,
    };
    let compare_offset = allow_auto_pattern
        && settings.pattern == Pattern::Rows
        && !settings.alternate
        && stepover <= radius
        && short_rows(&paths, radius);
    if settings.pattern == Pattern::Rows
        && geometry["top_face"] != true
        && geometry["selected_flat_faces"] != true
    {
        // A raster's first and last center lines sit inside its boundary.
        // Sweep the floor perimeter independently so wider rows cannot leave
        // material at the wall foot. Wall height is cut by the wall operation.
        paths.extend(
            loops(&region)
                .filter_map(|boundary| ring_path(boundary, settings.climb, options.tolerance_mm, true)),
        );
    }
    let (mut paths, restricted) = clip_fixture_paths(paths, built, depth, radius)?;
    // Optional contour passes use the same protected cutter-center region. Comparing
    // clipped traces cannot establish equal coverage around workholding; keep the rows.
    if compare_offset
        && !restricted
        && let Ok(offset) = flat_offset(&region, stepover, &settings, options, true)
        && offset.iter().map(|p| p.segments.len()).sum::<usize>() <= MAX_SEGMENTS
        && let Ok((offset, false)) = clip_fixture_paths(offset, built, depth, radius)
        && !offset.is_empty()
        && offset.len() < paths.len()
        && let Ok(offset_time) = finish_feed_minutes(&offset, built, depth)
        && let Ok(row_time) = finish_feed_minutes(&paths, built, depth)
        && offset_time < row_time
    {
        paths = offset;
        parameters.set("pattern", json!("offset"), "auto");
    }
    trace(built, paths, top, depth, top - depth)?;
    built["ramp_entry"] = json!(true);
    Ok(restricted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angled_one_way_facing_keeps_pass_direction_and_clear_ends() {
        let settings = PatternSettings::read(
            &json!({"pattern":"parallel","pass_angle_deg":30,"linking":"one-way"}),
            true,
        )
        .unwrap();
        let stock = json!({"min":[-15.,-10.,-3.],"max":[15.,10.,0.]});
        let paths = face_paths(&stock, &settings, 2., 2.5, 1., 0.5).unwrap();
        assert!(paths.len() > 4);
        for path in &paths {
            let [TraceSegment::Line { end_mm }] = path.segments.as_slice() else {
                panic!("one-way rows must be independent");
            };
            let start = settings.frame().scan(path.start_mm);
            let end = settings.frame().scan(*end_mm);
            assert!((start[1] - end[1]).abs() < 1e-9);
            assert!(end[0] > start[0]);
        }
        assert!(paths[0].start_mm[1] > paths.last().unwrap().start_mm[1]);
    }

    #[test]
    fn raster_does_not_link_across_holes() {
        let polygon = vec![[-5., -5.], [5., -5.], [5., 5.], [-5., 5.]];
        let hole = vec![[-1., -1.], [-1., 1.], [1., 1.], [1., -1.]];
        let polygons = [polygon, hole];
        assert_eq!(
            row_intervals(&polygons, 0., |p| p).unwrap(),
            [[-5., -1.], [1., 5.]]
        );
        assert!(!alternating_link(&polygons, [-2., 0.], [2., 0.]).unwrap());
        assert!(alternating_link(&polygons, [-3., -1.], [-2., 1.]).unwrap());
    }

    #[test]
    fn selected_flat_face_does_not_cut_its_coplanar_neighbor() {
        let patch = |lo, hi| {
            let [a, b, c, d] = rectangle(lo, hi, false).map(|[x, y]| [x, y, -2.]);
            vec![[a, b, c], [a, c, d]]
        };
        let selected = patch([-5., -5.], [0., 5.]);
        let mut triangles = selected.clone();
        triangles.extend(patch([0., -5.], [5., 5.]));
        let level = FlatLevel {
            z: -2.,
            triangles: selected,
        };
        let surface = SurfaceMesh {
            version: 1,
            units: "mm".into(),
            triangles: triangles.into(),
            surface_error_mm: 0.01,
            source: Value::Null,
        };
        let region = flat_region(
            level,
            surface,
            -2.,
            1.,
            ConstructionOptions::default(),
            true,
        )
        .unwrap();
        for (direction, descending) in [("climb", true), ("conventional", false)] {
            let settings = PatternSettings::read(
                &json!({"pattern":"parallel","cut_direction":direction,"linking":"one-way"}),
                false,
            )
            .unwrap();
            let passes = flat_rows(&region, 1., &settings).unwrap();
            assert!(passes.len() > 1);
            assert_eq!(
                passes[0].start_mm[1] > passes.last().unwrap().start_mm[1],
                descending
            );
            for path in passes {
                let [TraceSegment::Line { end_mm }] = path.segments.as_slice() else {
                    panic!("one-way passes retract between rows");
                };
                assert!(end_mm[0] > path.start_mm[0]);
                assert!(end_mm[0] + 1. <= 0.);
            }
        }
    }

    #[test]
    fn automatic_floor_contours_require_short_rows_and_unclipped_target_coverage() {
        fn finish(hi: Point, clamp_y: Option<f64>) -> (Value, bool) {
            let [a, b, c, d] = rectangle([0.; 2], hi, false).map(|[x, y]| [x, y, -18.]);
            let triangles = vec![[a, b, c], [a, c, d]];
            let geom = json!({"flat_levels": [{"z": -18., "triangles": triangles}]});
            let mut built = json!({
                "kind": "flat", "surface": SurfaceMesh {version: 1, units: "mm".into(),
                    triangles: triangles.into(), surface_error_mm: 0., source: Value::Null},
                "tolerance_mm": 0.00001, "stepover_mm": 1.44, "feed_z_mm": 2.,
                "feed_mm_min": 4500., "plunge_mm_min": 600.
            });
            if let Some(y) = clamp_y {
                built["limits"] = json!({"avoid": [{"top_z_mm": 0., "region": {
                    "version": 1, "units": "mm", "name": "clamp", "boundary_error_mm": 0.,
                    "components": [{"outer": {"vertices": [
                        [1.,y-0.5,0.], [2.,y-0.5,0.], [2.,y,0.], [1.,y,0.]]}}]}}]});
            }
            let mut parameters = Settings::default();
            parameters.set("pattern", json!("parallel"), "auto");
            let restricted = lower(
                &mut built,
                &geom,
                &json!({"stock":{"max":[64.,64.,0.]}}),
                &json!({"diameter":12.}),
                &mut parameters,
                true,
            )
            .unwrap();
            (parameters.values["pattern"].clone(), restricted)
        }
        assert_eq!(finish([4., 60.], None), (json!("offset"), false));
        // Rotating the ledge gives long rows. Keep their original one-way orientation.
        assert_eq!(finish([60., 4.], None), (json!("parallel"), false));
        // This clamp cuts the first ring only. A clamp inside the ledge cuts rows too.
        assert_eq!(finish([4., 60.], Some(-5.95)), (json!("parallel"), true));
        assert_eq!(finish([4., 60.], Some(20.)), (json!("parallel"), true));
    }

    #[test]
    fn flat_finish_protects_a_raised_island_and_retracts_before_returns() {
        let square = |half: f64, z| {
            let [a, b, c, d] = rectangle([-half; 2], [half; 2], false).map(|[x, y]| [x, y, z]);
            vec![[a, b, c], [a, c, d]]
        };
        let floor = square(5., -2.);
        let mut triangles = floor.clone();
        triangles.extend(square(1., -1.));
        let region = flat_region(
            FlatLevel {
                z: -2.,
                triangles: floor,
            },
            SurfaceMesh {
                version: 1,
                units: "mm".into(),
                triangles: triangles.into(),
                surface_error_mm: 0.01,
                source: Value::Null,
            },
            -2.,
            1.,
            ConstructionOptions::default(),
            false,
        )
        .unwrap();
        let paths = flat_rows(
            &region,
            0.4,
            &PatternSettings::read(&json!({"pattern":"parallel","linking":"one-way"}), false)
                .unwrap(),
        )
        .unwrap();
        assert!(paths.len() > 10);
        let mut split_rows = 0;
        for path in paths {
            let [TraceSegment::Line { end_mm }] = path.segments.as_slice() else {
                panic!("one-way rows must be independent");
            };
            assert!(end_mm[0] > path.start_mm[0]);
            if path.start_mm[1].abs() < 1. {
                assert!(end_mm[0] < -2. || path.start_mm[0] > 2.);
                split_rows += 1;
            }
        }
        assert!(split_rows >= 2);
    }
}
