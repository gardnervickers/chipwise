//! Display geometry derived from the same STEP mesh and work frames as the planner.

use base64::Engine;
use camlib::motion::{Curve, MoveKind, Vec3};
use chipwise_cam::{Bounds, Part, Planned};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::presentation::rounded;

#[derive(Clone, Copy)]
struct Frame {
    origin: Vec3,
    rows: [Vec3; 3],
}

impl Frame {
    fn from_setup(setup: &Value) -> Result<Self, String> {
        Ok(Self {
            origin: read(&setup["origin_model"], "setup origin")?,
            rows: read(&setup["rotation"], "setup rotation")?,
        })
    }

    fn direction(self, direction: Vec3) -> Vec3 {
        self.rows.map(|row| dot(row, direction))
    }

    fn work(self, point: Vec3) -> Vec3 {
        self.direction(std::array::from_fn(|i| point[i] - self.origin[i]))
    }

    fn model(self, point: Vec3) -> Vec3 {
        std::array::from_fn(|i| {
            self.origin[i] + (0..3).map(|j| self.rows[j][i] * point[j]).sum::<f64>()
        })
    }
}

fn read<T: DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    T::deserialize(value).map_err(|error| format!("{label}: {error}"))
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn feature_kind(family: &str) -> Option<&str> {
    Some(match family {
        // A pattern already contains individually counted holes.
        "" | "hole_patterns" => return None,
        "bosses" => "boss",
        "open_pockets" | "closed_pockets" => "pocket",
        "oriented_chamfers" => "chamfer",
        family => family.strip_suffix('s').unwrap_or(family),
    })
}

fn machining_features(part: &Part) -> impl Iterator<Item = (&Value, &str)> {
    values(&part.analysis["features"])
        .iter()
        .filter_map(|feature| Some((feature, feature_kind(feature["family"].as_str()?)?)))
}

pub(crate) fn feature_count(part: &Part) -> usize {
    machining_features(part)
        .filter_map(|(feature, _)| feature["id"].as_str())
        .collect::<BTreeSet<_>>()
        .len()
}

fn display_setup<'a>(planned: &'a Planned, setup: Option<&str>) -> Result<&'a Value, String> {
    let setups = values(&planned.plan["setups"]);
    if let Some(id) = setup {
        return setups
            .iter()
            .find(|setup| setup["id"] == id)
            .ok_or_else(|| format!("unknown setup {id:?}"));
    }
    setups
        .first()
        .ok_or_else(|| "plan has no display setup".into())
}

pub(crate) fn display_bounds(part: &Part, planned: &Planned) -> Result<Bounds, String> {
    let frame = Frame::from_setup(display_setup(planned, None)?)?;
    // Supported setup rotations are signed axis permutations, so opposite
    // model-space box corners are still opposite corners in work coordinates.
    let a = frame.work(part.bbox.min);
    let b = frame.work(part.bbox.max);
    Ok(Bounds {
        min: std::array::from_fn(|i| a[i].min(b[i])),
        max: std::array::from_fn(|i| a[i].max(b[i])),
    })
}

fn part_positions(part: &Part) -> Result<Vec<Vec3>, String> {
    let flat = values(&part.mesh["positions"]);
    if !flat.len().is_multiple_of(3) {
        return Err("invalid STEP mesh positions".into());
    }
    flat.chunks_exact(3).map(position).collect()
}

fn position(coordinates: &[Value]) -> Result<Vec3, String> {
    let number = |i: usize| coordinates[i].as_f64().ok_or("invalid mesh position");
    Ok([number(0)?, number(1)?, number(2)?])
}

fn part_indices(part: &Part) -> Result<Vec<u32>, String> {
    read(&part.mesh["indices"], "STEP mesh indices")
}

pub(crate) fn face_id(index: usize) -> String {
    format!("face-{index}")
}

pub(crate) fn face_name(face: &Value) -> &str {
    face["name"]
        .as_str()
        .unwrap_or_else(|| match face["kind"].as_str() {
            Some("plane") => "Planar face",
            Some("cylinder") => "Cylindrical face",
            Some("cone") => "Conical face",
            Some("torus") => "Toroidal face",
            _ => "Face",
        })
}

fn edge_id(index: usize) -> String {
    format!("edge-{index}")
}

fn face_triangles(part: &Part) -> Result<Vec<[usize; 2]>, String> {
    read(&part.mesh["faces"], "STEP mesh face ranges")
}

fn edge_polylines(part: &Part) -> impl Iterator<Item = Result<Vec<Vec3>, String>> + '_ {
    values(&part.mesh["edges"])
        .iter()
        .map(|edge| values(edge).chunks_exact(3).map(position).collect())
}

pub(crate) fn mesh(
    part: &Part,
    planned: &Planned,
    what: &str,
    setup: Option<&str>,
) -> Result<Vec<u8>, String> {
    let setup = display_setup(planned, setup)?;
    let frame = Frame::from_setup(setup)?;
    let mut glb = Glb::default();
    match what {
        "part" => {
            let vertices = part_positions(part)?
                .into_iter()
                .map(|point| frame.work(point))
                .collect::<Vec<_>>();
            let indices = part_indices(part)?;
            let mut face_ids = vec![None; indices.len() / 3];
            for (index, [start, count]) in face_triangles(part)?.into_iter().enumerate() {
                let triangles = face_ids
                    .get_mut(start..start + count)
                    .ok_or("face range outside STEP mesh")?;
                triangles.fill(Some(face_id(index)));
            }
            glb.triangles(&vertices, &indices, None, json!({"faceIds": face_ids}))?;
            for (index, polyline) in edge_polylines(part).enumerate() {
                let vertices = polyline?
                    .into_iter()
                    .map(|point| frame.work(point))
                    .collect::<Vec<_>>();
                glb.line_strip(&vertices, json!({"edgeId": edge_id(index)}));
            }
        }
        "stock" => {
            let bounds = read(&setup["stock"], "work stock bounds")?;
            glb.box_mesh(bounds, Value::Null)?;
        }
        "fixtures" => {
            for fixture in values(&setup["fixtures"]) {
                let bounds = read(fixture, "resolved fixture bounds")?;
                glb.box_mesh(
                    bounds,
                    json!({
                        "fixtureId": fixture["id"],
                        "name": fixture["label"],
                        "kind": fixture["kind"],
                        "appliesTo": fixture["appliesTo"],
                    }),
                )?;
            }
        }
        _ => return Err("mesh what must be part, stock or fixtures".into()),
    }
    glb.finish()
}

pub(crate) fn features(
    part: &Part,
    planned: &Planned,
    setup: Option<&str>,
) -> Result<Value, String> {
    let frame = Frame::from_setup(display_setup(planned, setup)?)?;
    let vertices = part_positions(part)?;
    let indices = part_indices(part)?;
    let face_ranges = face_triangles(part)?;
    let top = vertices
        .iter()
        .map(|point| frame.work(*point)[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let mut top_faces = BTreeSet::new();
    let mut result = Vec::new();
    for face in values(&part.analysis["faces"]) {
        let index: usize = read(&face["id"], "STEP face ID")?;
        let id = face_id(index);
        let centroid = frame.work(read(&face["centroid"], "STEP face centroid")?);
        let normal = read(&face["direction"], "STEP face normal")
            .map(|direction| frame.direction(direction))
            .unwrap_or_default();
        let is_top =
            face["kind"] == "plane" && normal[2] > 0.999 && (centroid[2] - top).abs() <= 0.05;
        if is_top {
            top_faces.insert(index);
        }
        let name = face_name(face);
        result.push(json!({
            "id":id, "kind":"face", "name":name, "faces":[id], "z":rounded(centroid[2], 100.),
            "tags": if is_top {vec!["top"]} else {vec![]}
        }));
    }
    let mut hole_faces = BTreeSet::new();
    let mut pocket_faces = BTreeSet::new();
    for (feature, kind) in machining_features(part) {
        let face_numbers: Vec<usize> = read(&feature["faces"], "recognised feature faces")?;
        if kind == "hole" {
            hole_faces.extend(face_numbers.iter().copied());
        }
        if matches!(kind, "pocket" | "slot") {
            pocket_faces.extend(face_numbers.iter().copied());
        }
        let record = &feature["record"];
        let z = ["location", "center", "origin", "at"]
            .into_iter()
            .find_map(|key| read(&record[key], key).ok())
            .map(|point| frame.work(point)[2]);
        let tags = if z.is_some_and(|z| (z - top).abs() <= 0.05)
            || face_numbers.iter().any(|index| top_faces.contains(index))
        {
            vec!["top"]
        } else {
            vec![]
        };
        let length = |key: &str| record[key].as_f64().map(|value| rounded(value, 100.));
        let size = match (length("length"), length("width")) {
            (Some(length), Some(width)) => json!([length, width]),
            _ => json!(length("width")),
        };
        result.push(json!({
            "id":feature["id"], "kind":kind, "name":feature["description"],
            "faces":face_numbers.into_iter().map(face_id).collect::<Vec<_>>(),
            "z":z.map(|value| rounded(value, 100.)), "size":size,
            "dia":length("diameter"), "depth":length("depth"), "tags":tags,
        }));
    }
    let incidence = boundary_incidence(&vertices, &indices, &face_ranges)?;
    for (index, polyline) in edge_polylines(part).enumerate() {
        let polyline = polyline?;
        if polyline.len() < 2 {
            continue;
        }
        let neighbors = incident_faces(&incidence, &polyline);
        let elevations = polyline.iter().map(|point| frame.work(*point)[2]);
        let (min, max) = elevations.fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), z| {
            (min.min(z), max.max(z))
        });
        let top_edge = (min - top).abs() <= 0.05 && (max - top).abs() <= 0.05;
        let mut tags = Vec::new();
        if top_edge {
            tags.push("top");
        }
        if neighbors.iter().any(|index| hole_faces.contains(index)) && max - min <= 0.05 {
            tags.push("hole-edge");
        } else if top_edge
            && neighbors.iter().any(|index| top_faces.contains(index))
            && !neighbors.iter().any(|index| pocket_faces.contains(index))
        {
            tags.push("outer");
        }
        result.push(json!({
            "id":edge_id(index), "kind":"edge", "z":rounded((min + max) / 2., 100.),
            "faces":neighbors.into_iter().map(face_id).collect::<Vec<_>>(), "tags":tags,
        }));
    }
    Ok(json!(result))
}

// Specify exposes display edge polylines and per-face triangles separately. Use
// shared boundary samples to associate them for the geometry picker.
type Incidence = HashMap<[i64; 3], Vec<usize>>;

fn boundary_incidence(
    vertices: &[Vec3],
    indices: &[u32],
    ranges: &[[usize; 2]],
) -> Result<Incidence, String> {
    let mut incidence = Incidence::new();
    for (face, &[start, count]) in ranges.iter().enumerate() {
        let mut edges: HashMap<[u32; 2], u32> = HashMap::new();
        for tri in indices
            .get(start * 3..(start + count) * 3)
            .ok_or("face range outside STEP mesh")?
            .chunks_exact(3)
        {
            for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
        for (edge, uses) in edges {
            if uses == 1 {
                for vertex in edge {
                    let point = vertices
                        .get(vertex as usize)
                        .ok_or("invalid vertex index")?;
                    let faces = incidence.entry(point_key(*point)).or_default();
                    if faces.last() != Some(&face) {
                        faces.push(face);
                    }
                }
            }
        }
    }
    Ok(incidence)
}

fn point_key(point: Vec3) -> [i64; 3] {
    point.map(|coordinate| (coordinate * 1e5).round() as i64)
}

fn incident_faces(incidence: &Incidence, polyline: &[Vec3]) -> Vec<usize> {
    let mut counts = BTreeMap::<usize, usize>::new();
    let points = polyline
        .iter()
        .map(|point| point_key(*point))
        .collect::<BTreeSet<_>>();
    for point in points {
        for face in incidence.get(&point).into_iter().flatten() {
            *counts.entry(*face).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter_map(|(face, count)| (count >= 2).then_some(face))
        .collect()
}

pub(crate) fn toolpaths(
    planned: &Planned,
    snapshot: &Value,
    ops: Option<&str>,
    setup_id: Option<&str>,
    lines: Option<&BTreeMap<String, Vec<Option<u64>>>>,
) -> Result<Value, String> {
    let selected = ops
        .filter(|raw| !raw.is_empty())
        .map(|raw| {
            raw.split(',')
                .map(|number| {
                    number
                        .parse::<u64>()
                        .map_err(|_| "ops must contain display numbers")
                })
                .collect::<Result<BTreeSet<_>, _>>()
        })
        .transpose()?;
    let display = Frame::from_setup(display_setup(planned, setup_id)?)?;
    let mut result = Vec::new();
    for setup in values(&snapshot["setups"]) {
        if setup_id.is_some_and(|id| setup["id"] != id) {
            continue;
        }
        let Some(program) = planned
            .programs
            .iter()
            .find(|program| setup["id"] == program.setup)
        else {
            continue;
        };
        let engine_setup = values(&planned.plan["setups"])
            .iter()
            .find(|entry| entry["id"] == program.setup)
            .ok_or("program setup not found")?;
        let work = Frame::from_setup(engine_setup)?;
        let point = |position| display.work(work.model(position));
        let tool_axis = display.direction(work.rows[2]);
        for op in values(&setup["ops"]) {
            let id = op["id"].as_str().ok_or("operation has no ID")?;
            if selected
                .as_ref()
                .is_some_and(|numbers| op["n"].as_u64().is_none_or(|n| !numbers.contains(&n)))
            {
                continue;
            }
            let mut encoded = Vec::new();
            let mut kinds = Vec::new();
            let mut line_map = Vec::new();
            let mut playback = Vec::new();
            if let Some(range) = program.operations.iter().find(|range| range.id == id) {
                let motions = program
                    .motions
                    .get(range.start as usize..range.end as usize)
                    .ok_or("operation motion range outside program")?;
                let op_lines = lines.and_then(|lines| lines.get(id));
                for (index, motion) in motions.iter().enumerate() {
                    let line = op_lines.and_then(|map| map.get(index)).copied().flatten();
                    let kind = match motion.kind {
                        MoveKind::Rapid | MoveKind::Shift => "rapid",
                        MoveKind::Lead | MoveKind::Link | MoveKind::Retract => "lead",
                        MoveKind::Plunge => "plunge",
                        _ => "cut",
                    };
                    let parts = display_parts(&motion.curve);
                    let mut movement =
                        json!({"segments":parts, "feed":motion.feed_mm_min, "tool":motion.tool});
                    if let Curve::Arc {
                        center,
                        plane,
                        sweep_rad,
                        ..
                    }
                    | Curve::Helix {
                        center,
                        plane,
                        sweep_rad,
                        ..
                    } = &motion.curve
                    {
                        let axis = plane.axes()[2];
                        movement["arc"] = json!({
                            "center":point(*center),
                            "normal":display.direction(work.rows[axis]),
                            "sweep":sweep_rad,
                        });
                    }
                    playback.push(movement);
                    let mut start = point(motion.curve.start());
                    let prepared = if parts > 1 {
                        Some(motion.curve.prepare(0.09)?)
                    } else {
                        None
                    };
                    for part in 1..=parts {
                        let next = match &prepared {
                            Some(curve) => curve.position(part as f64 / parts as f64)?,
                            None => motion.curve.end(),
                        };
                        let end = point(next);
                        for coordinate in start.into_iter().chain(end) {
                            encoded.extend_from_slice(&(coordinate as f32).to_le_bytes());
                        }
                        kinds.push(kind);
                        line_map.push(line);
                        start = end;
                    }
                }
            }
            result.push(json!({
                "id":id, "segments":base64::engine::general_purpose::STANDARD.encode(encoded),
                "kinds":kinds, "lineMap":line_map, "motions":playback, "toolAxis":tool_axis,
            }));
        }
    }
    Ok(json!({"ops": result}))
}

fn display_parts(curve: &Curve) -> usize {
    match curve {
        Curve::Line { .. } => 1,
        Curve::Arc {
            start,
            center,
            plane,
            sweep_rad,
            ..
        }
        | Curve::Helix {
            start,
            center,
            plane,
            sweep_rad,
            ..
        } => {
            let [u, v, _] = plane.axes();
            let radius = (start[u] - center[u]).hypot(start[v] - center[v]);
            let span = 2. * (1. - (0.05 / radius).min(1.)).acos();
            // Bound both visible chord error and the work for exceptionally large arcs.
            (sweep_rad.abs() / span.min(std::f64::consts::FRAC_PI_8))
                .ceil()
                .clamp(1., 4096.) as usize
        }
    }
}

/// Resolve an engine motion ID to the zero-based index in the full display stream.
pub(crate) fn display_move_index(planned: &Planned, setup: &str, motion: u64) -> Option<usize> {
    let mut index = 0;
    for program in &planned.programs {
        for item in &program.motions {
            if program.setup == setup && item.id == motion {
                return Some(index);
            }
            index += display_parts(&item.curve);
        }
    }
    None
}

/// Translate STEP-model coordinates into the viewport's work frame.
pub(crate) fn display_model_point(planned: &Planned, xyz: Vec3) -> Option<Vec3> {
    Frame::from_setup(display_setup(planned, None).ok()?)
        .ok()
        .map(|frame| frame.work(xyz))
}

/// Translate a setup-local verification witness into the viewport's work frame.
pub(crate) fn display_point(planned: &Planned, setup: &str, xyz: Vec3) -> Option<Vec3> {
    let display = Frame::from_setup(display_setup(planned, None).ok()?).ok()?;
    let work = values(&planned.plan["setups"])
        .iter()
        .find(|entry| entry["id"] == setup)?;
    let work = Frame::from_setup(work).ok()?;
    Some(display.work(work.model(xyz)))
}

/// The stock mesh uses the verifier's sampled upper heightfield. The colours
/// compare it against the projected part surface at the sample centres.
pub(crate) fn deviation(
    part: &Part,
    planned: &Planned,
    simulation: &Value,
) -> Result<Vec<u8>, String> {
    let setup = display_setup(planned, None)?;
    let frame = Frame::from_setup(setup)?;
    let value = values(&simulation["setups"])
        .iter()
        .find(|entry| entry["setup"] == setup["id"])
        .ok_or("no stock simulation for the display setup")?;
    let stock = &value["stock"];
    let bounds: Bounds = read(stock, "simulation bounds")?;
    let [nx, ny] = [
        read::<usize>(&stock["width"], "stock width")?,
        read(&stock["height"], "stock height")?,
    ];
    let heights: Vec<f64> = read(&stock["heights_mm"], "stock heights")?;
    if nx == 0 || ny == 0 || nx.checked_mul(ny) != Some(heights.len()) {
        return Err("stock heightfield dimensions do not match".into());
    }
    let samples = Samples {
        bounds,
        size: [nx, ny],
        spacing: [
            (bounds.max[0] - bounds.min[0]) / nx as f64,
            (bounds.max[1] - bounds.min[1]) / ny as f64,
        ],
    };
    let tolerance = value["leftover"]["tolerance_mm"].as_f64().unwrap_or(0.1);
    let vertices = part_positions(part)?
        .into_iter()
        .map(|point| frame.work(point))
        .collect::<Vec<_>>();
    let indices = part_indices(part)?;
    let targets = samples.target_heights(&vertices, &indices)?;
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    let mut colors = Vec::new();
    for (index, (&z, target)) in heights.iter().zip(targets).enumerate() {
        if target.is_none() && z <= bounds.min[2] + tolerance {
            continue;
        }
        let [x, y] = samples.point(index % nx, index / nx, 0.);
        let [dx, dy] = samples.spacing;
        let color = match z - target.unwrap_or(bounds.min[2]) {
            delta if delta > tolerance => [0.10, 0.39, 1.0],
            delta if delta < -tolerance => [1.0, 0.13, 0.13],
            _ => [0.07, 0.73, 0.23],
        };
        quad(
            &mut positions,
            &mut indices,
            [
                [x, y, z],
                [x + dx, y, z],
                [x + dx, y + dy, z],
                [x, y + dy, z],
            ],
        );
        colors.extend([color; 4]);
    }
    let mut glb = Glb::default();
    glb.triangles(&positions, &indices, Some(&colors), Value::Null)?;
    glb.finish()
}

struct Samples {
    bounds: Bounds,
    size: [usize; 2],
    spacing: [f64; 2],
}

impl Samples {
    fn point(&self, x: usize, y: usize, offset: f64) -> [f64; 2] {
        std::array::from_fn(|axis| {
            self.bounds.min[axis] + ([x, y][axis] as f64 + offset) * self.spacing[axis]
        })
    }

    fn target_heights(
        &self,
        vertices: &[Vec3],
        indices: &[u32],
    ) -> Result<Vec<Option<f64>>, String> {
        let [nx, ny] = self.size;
        let mut target = vec![None::<f64>; nx * ny];
        let vertex = |index: u32| {
            vertices
                .get(index as usize)
                .copied()
                .ok_or("invalid STEP mesh index")
        };
        for triangle in indices.chunks_exact(3) {
            let [a, b, c] = [
                vertex(triangle[0])?,
                vertex(triangle[1])?,
                vertex(triangle[2])?,
            ];
            let area = signed_area(a, b, c);
            if area.abs() < 1e-10 {
                continue;
            }
            let [[x0, x1], [y0, y1]] = std::array::from_fn(|axis| {
                let coordinate =
                    |value| ((value - self.bounds.min[axis]) / self.spacing[axis]) as usize;
                [
                    coordinate(a[axis].min(b[axis]).min(c[axis])).min(self.size[axis] - 1),
                    coordinate(a[axis].max(b[axis]).max(c[axis])).min(self.size[axis] - 1),
                ]
            });
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let [px, py] = self.point(x, y, 0.5);
                    let p = [px, py, 0.];
                    let weights = [
                        signed_area(p, b, c),
                        signed_area(a, p, c),
                        signed_area(a, b, p),
                    ]
                    .map(|value| value / area);
                    if weights.iter().all(|w| *w >= -1e-8) {
                        let z = dot(weights, [a[2], b[2], c[2]]);
                        let cell = &mut target[y * nx + x];
                        *cell = Some(cell.map_or(z, |height| height.max(z)));
                    }
                }
            }
        }
        Ok(target)
    }
}

fn signed_area(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn quad(vertices: &mut Vec<Vec3>, indices: &mut Vec<u32>, points: [Vec3; 4]) {
    let offset = vertices.len() as u32;
    vertices.extend(points);
    indices.extend([0, 1, 2, 0, 2, 3].map(|index| index + offset));
}

#[derive(Default)]
struct Glb {
    buffer: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
}

impl Glb {
    fn positions(&mut self, points: &[Vec3]) -> usize {
        let points = points
            .iter()
            .map(|point| point.map(|v| v as f32))
            .collect::<Vec<_>>();
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for point in &points {
            for i in 0..3 {
                min[i] = min[i].min(point[i]);
                max[i] = max[i].max(point[i]);
            }
        }
        let accessor = self.vectors(&points);
        self.accessors[accessor]["min"] = json!(min);
        self.accessors[accessor]["max"] = json!(max);
        accessor
    }

    fn vectors(&mut self, values: &[[f32; 3]]) -> usize {
        let offset = self.buffer.len();
        self.buffer
            .extend(values.iter().flatten().flat_map(|&v| v.to_le_bytes()));
        self.accessor(offset, 34962, 5126, "VEC3", values.len())
    }

    fn accessor(
        &mut self,
        offset: usize,
        target: u32,
        component: u32,
        kind: &str,
        count: usize,
    ) -> usize {
        let view = self.views.len();
        self.views.push(json!({
            "buffer":0, "byteOffset":offset, "byteLength":self.buffer.len()-offset, "target":target,
        }));
        let index = self.accessors.len();
        self.accessors.push(json!({
            "bufferView":view, "componentType":component, "count":count, "type":kind,
        }));
        index
    }

    fn primitive(&mut self, primitive: Value, extras: Value) {
        let index = self.meshes.len();
        self.meshes.push(json!({"primitives":[primitive]}));
        let mut node = json!({"mesh":index});
        if !extras.is_null() {
            node["extras"] = extras;
        }
        self.nodes.push(node);
    }

    fn triangles(
        &mut self,
        points: &[Vec3],
        indices: &[u32],
        colors: Option<&[[f32; 3]]>,
        extras: Value,
    ) -> Result<(), String> {
        if indices.is_empty() {
            return Ok(());
        }
        let normal = vertex_normals(points, indices)?;
        let positions = self.positions(points);
        let normals = self.vectors(&normal);
        let offset = self.buffer.len();
        self.buffer
            .extend(indices.iter().flat_map(|&index| index.to_le_bytes()));
        let index = self.accessor(offset, 34963, 5125, "SCALAR", indices.len());
        let mut primitive = json!({
            "attributes":{"POSITION":positions,"NORMAL":normals}, "indices":index, "material":0,
        });
        if let Some(colors) = colors {
            primitive["attributes"]["COLOR_0"] = json!(self.vectors(colors));
        }
        if !extras.is_null() {
            primitive["extras"] = extras;
        }
        self.primitive(primitive, Value::Null);
        Ok(())
    }

    fn line_strip(&mut self, points: &[Vec3], extras: Value) {
        if points.len() < 2 {
            return;
        }
        let positions = self.positions(points);
        self.primitive(
            json!({
                "attributes":{"POSITION":positions}, "mode":3, "material":1,
            }),
            extras,
        );
    }

    fn box_mesh(&mut self, bounds: Bounds, extras: Value) -> Result<(), String> {
        let [x0, y0, z0] = bounds.min;
        let [x1, y1, z1] = bounds.max;
        let [a, b, c, d] = [[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0]];
        let [e, f, g, h] = [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]];
        let mut points = Vec::with_capacity(24);
        let mut indices = Vec::with_capacity(36);
        for face in [
            [d, c, b, a],
            [e, f, g, h],
            [a, b, f, e],
            [b, c, g, f],
            [c, d, h, g],
            [d, a, e, h],
        ] {
            quad(&mut points, &mut indices, face);
        }
        self.triangles(&points, &indices, None, extras)
    }

    fn finish(mut self) -> Result<Vec<u8>, String> {
        let mut document = json!({
            "asset":{"version":"2.0","generator":"Chipwise CAM"},
            "scene":0, "scenes":[{}],
        });
        if !self.buffer.is_empty() {
            document["scenes"][0]["nodes"] = json!((0..self.nodes.len()).collect::<Vec<_>>());
            document["nodes"] = json!(self.nodes);
            document["meshes"] = json!(self.meshes);
            document["accessors"] = json!(self.accessors);
            document["bufferViews"] = json!(self.views);
            document["buffers"] = json!([{"byteLength":self.buffer.len()}]);
            document["materials"] = json!([
                {"pbrMetallicRoughness":{"metallicFactor":0,"roughnessFactor":0.85},"doubleSided":true},
                {"pbrMetallicRoughness":{"baseColorFactor":[0.05,0.08,0.12,1],"metallicFactor":0,"roughnessFactor":1}}
            ]);
        }
        let mut json = serde_json::to_vec(&document).map_err(|error| error.to_string())?;
        json.resize(json.len().next_multiple_of(4), b' ');
        self.buffer.resize(self.buffer.len().next_multiple_of(4), 0);
        let bytes = 12
            + 8
            + json.len()
            + if self.buffer.is_empty() {
                0
            } else {
                8 + self.buffer.len()
            };
        let bytes = u32::try_from(bytes).map_err(|_| "viewport mesh is too large")?;
        let mut glb = Vec::with_capacity(bytes as usize);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&bytes.to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"JSON");
        glb.extend_from_slice(&json);
        if !self.buffer.is_empty() {
            glb.extend_from_slice(&(self.buffer.len() as u32).to_le_bytes());
            glb.extend_from_slice(b"BIN\0");
            glb.append(&mut self.buffer);
        }
        Ok(glb)
    }
}

fn vertex_normals(points: &[Vec3], indices: &[u32]) -> Result<Vec<[f32; 3]>, String> {
    let mut normals = vec![[0.; 3]; points.len()];
    if !indices.len().is_multiple_of(3) {
        return Err("indices do not form triangles".into());
    }
    for triangle in indices.chunks_exact(3) {
        let point = |index: usize| {
            points
                .get(triangle[index] as usize)
                .copied()
                .ok_or("mesh index out of bounds")
        };
        let [a, b, c] = [point(0)?, point(1)?, point(2)?];
        let ab: Vec3 = std::array::from_fn(|i| b[i] - a[i]);
        let ac: Vec3 = std::array::from_fn(|i| c[i] - a[i]);
        let normal: Vec3 = std::array::from_fn(|i| {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            ab[j] * ac[k] - ab[k] * ac[j]
        });
        for &index in triangle {
            for (component, delta) in normals[index as usize].iter_mut().zip(normal) {
                *component += delta;
            }
        }
    }
    Ok(normals
        .into_iter()
        .map(|normal| {
            let length = dot(normal, normal).sqrt();
            if length > 0. {
                normal.map(|value| (value / length) as f32)
            } else {
                [0., 0., 1.]
            }
        })
        .collect())
}
