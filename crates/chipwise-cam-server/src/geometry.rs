//! Display geometry derived from the same STEP mesh and work frames as the planner.

use base64::Engine;
use camlib::motion::{Curve, Motion, MoveKind, Vec3};
use chipwise_cam::engagement_path::display_parts as fine_display_parts;
use chipwise_cam::{Bounds, Operation, Part, Planned};
use serde::{Serialize, Serializer, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{self, Write},
};

use crate::presentation::rounded;

#[derive(Clone, Copy)]
pub(crate) struct Frame {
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
        "recesses" => "recess",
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

pub(crate) fn display_frame(planned: &Planned, setup: Option<&str>) -> Result<Frame, String> {
    Frame::from_setup(display_setup(planned, setup)?)
}

pub(crate) fn display_bounds(part: &Part, planned: &Planned) -> Result<Bounds, String> {
    let frame = display_frame(planned, None)?;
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
    let setup = display_setup(planned, setup)?;
    let frame = Frame::from_setup(setup)?;
    let hole_edge_labels = &setup["hole_edge_labels"];
    let hole_edge_diameters = &setup["hole_edge_diameters"];
    let outer_top_edges = values(&setup["outer_top_edge_ids"]);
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
    for (feature, kind) in machining_features(part) {
        let face_numbers: Vec<usize> = read(&feature["faces"], "recognised feature faces")?;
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
        let (min, max) = extent(polyline.iter().map(|point| frame.work(*point)[2]));
        let z = rounded((min + max) / 2., 100.);
        let length = rounded(
            polyline
                .windows(2)
                .map(|points| {
                    let [a, b] = [points[0], points[1]];
                    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
                })
                .sum::<f64>(),
            100.,
        );
        let top_edge = (min - top).abs() <= 0.05 && (max - top).abs() <= 0.05;
        let mut tags = Vec::new();
        if top_edge {
            tags.push("top");
        }
        let native_id = index.to_string();
        let hole_name = hole_edge_labels[&native_id].as_str();
        let outer = outer_top_edges
            .iter()
            .any(|id| id.as_str() == Some(native_id.as_str()));
        if hole_name.is_some() {
            tags.push("hole-edge");
        } else if outer {
            tags.push("outer");
        }
        let name = hole_name.map_or_else(
            || {
                let edge = if outer {
                    "Outer top edge"
                } else if polyline.len() == 2 {
                    "Straight edge"
                } else {
                    "Curved edge"
                };
                format!("{edge}, {length} mm @Z{z}")
            },
            str::to_owned,
        );
        result.push(json!({
            "id":edge_id(index), "kind":"edge", "name":name, "z":z, "size":length,
            "dia":hole_edge_diameters[&native_id], "faces":neighbors.into_iter().map(face_id).collect::<Vec<_>>(),
            "tags":tags,
        }));
    }
    Ok(json!(result))
}

fn extent(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
        (low.min(value), high.max(value))
    })
}

pub(crate) fn chamfer_edge_notes(geometry: &Value, op: &Operation, outcome: &Value) -> Vec<Value> {
    if op.kind != "edge_chamfer" || !op.enabled {
        return Vec::new();
    }
    let mut notes = BTreeSet::new();
    let mut collect =
        |region: &Value, status: &str, reason: Option<&str>, restricted: &[String]| {
            let selected = region["selected_edge_ids"].as_array();
            let selected_ids = |key| {
                values(&region[key])
                    .iter()
                    .filter(|id| selected.is_none_or(|selected| selected.contains(id)))
                    .filter_map(Value::as_str)
            };
            if matches!(status, "refused" | "noTool" | "skipped" | "uncertain") {
                if let Some(reason) = reason {
                    for id in selected_ids("edge_ids") {
                        notes.insert((format!("edge-{id}"), "deferred", reason.to_owned()));
                    }
                }
            } else if status == "generated" {
                for id in selected_ids("edge_stop_limits") {
                    notes.insert((
                        format!("edge-{id}"),
                        "limited",
                        "Stops short of a raised shoulder. Deburr the remaining ends separately."
                            .into(),
                    ));
                }
                for id in restricted {
                    notes.insert((
                        format!("edge-{id}"),
                        "limited",
                        "Workholding blocks some or all of this edge. Deburr after refixturing."
                            .into(),
                    ));
                }
            }
        };
    if let Some(regions) = geometry["regions"].as_array() {
        for (region, result) in regions.iter().zip(&op.regions) {
            collect(
                region,
                &result.status,
                result.reason.as_deref(),
                &result.restricted_chamfer_edges,
            );
        }
    } else {
        let restricted = op
            .calculated
            .as_ref()
            .map_or(&[][..], |params| values(&params["restrictedChamferEdges"]))
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        collect(
            geometry,
            outcome["status"].as_str().unwrap_or_default(),
            outcome["reason"].as_str(),
            &restricted,
        );
    }
    notes
        .into_iter()
        .map(|(id, status, reason)| json!({"id":id,"status":status,"reason":reason}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chamfer_presets_explain_deferred_and_limited_edges() {
        let geometry = json!({"regions":[
            {"edge_ids":["1","2"],"selected_edge_ids":["2"]},
            {"edge_ids":["3","4","5"],"selected_edge_ids":["3","4"],"edge_stop_limits":["3","5"]},
        ]});
        let op = serde_json::from_value(json!({"kind":"edge_chamfer","regions":[
            {"id":"chamfer-0","name":"Counterbore floor","status":"noTool","params":{},
             "reason":"The shank does not fit the counterbore opening. Use Ø4 mm or smaller."},
            {"id":"chamfer-1","name":"Outer edges","status":"generated","params":{},
             "restricted_chamfer_edges":["4"]},
        ]}))
        .unwrap();
        let notes = chamfer_edge_notes(&geometry, &op, &Value::Null);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0]["id"], "edge-2");
        assert_eq!(notes[0]["status"], "deferred");
        assert!(notes[0]["reason"].as_str().unwrap().contains("Use Ø4 mm"));
        assert_eq!(notes[1]["id"], "edge-3");
        assert_eq!(notes[1]["status"], "limited");
        assert!(
            notes[1]["reason"]
                .as_str()
                .unwrap()
                .contains("raised shoulder")
        );
        assert_eq!(notes[2]["id"], "edge-4");
        assert_eq!(notes[2]["status"], "limited");
        assert!(notes[2]["reason"].as_str().unwrap().contains("Workholding"));
    }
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

pub(crate) fn toolpath_selection(ops: Option<&str>) -> Result<Option<BTreeSet<u64>>, &'static str> {
    ops.filter(|raw| !raw.is_empty())
        .map(|raw| {
            raw.split(',')
                .map(|number| {
                    number
                        .parse::<u64>()
                        .map_err(|_| "ops must contain display numbers")
                })
                .collect::<Result<BTreeSet<_>, _>>()
        })
        .transpose()
}

/// Project the candidate's real cutting chords into the current job viewport.
/// Each retained pair is one actual segment. Dropping pairs for large previews
/// must never draw a diagonal across skipped cuts, lifts, or positioning moves.
pub(crate) fn roughing_preview(planned: &Planned, op_id: &str) -> Result<Value, String> {
    const MAX_SEGMENTS: usize = 8192;
    let (program, op) = planned
        .programs
        .iter()
        .find_map(|p| {
            p.operations
                .iter()
                .find(|op| op.id == op_id)
                .map(|op| (p, op))
        })
        .ok_or("operation has no generated toolpath")?;
    let setup = values(&planned.plan["setups"])
        .iter()
        .find(|s| s["id"] == program.setup)
        .ok_or("operation setup is missing")?;
    let work = Frame::from_setup(setup)?;
    let display = Frame::from_setup(display_setup(planned, None)?)?;
    let motions = program
        .motions
        .get(op.start as usize..op.end as usize)
        .ok_or("operation motion range outside program")?;
    let cuts = motions
        .iter()
        .filter(|m| !matches!(m.kind, MoveKind::Rapid | MoveKind::Shift));
    let detail = display_detail(program.motions.len());
    let total: usize = cuts.clone().map(|m| display_parts(&m.curve, detail)).sum();
    let stride = total.div_ceil(MAX_SEGMENTS).max(1);
    let mut index = 0usize;
    let mut segments: Vec<[f64; 6]> = Vec::with_capacity(total.div_ceil(stride));
    let scheduled = planned
        .job
        .operations
        .iter()
        .find(|o| o.id == op_id)
        .and_then(|o| o.calculated.as_ref())
        .is_some_and(|v| v["forceLimit"]["status"] == "verified");
    let mut feeds = scheduled.then(Vec::new);
    for m in cuts {
        visit_display_chords(
            &m.curve,
            display_parts(&m.curve, detail),
            display,
            work,
            |a, b| {
                if index.is_multiple_of(stride) {
                    let [x, y, z] = a;
                    let [u, v, w] = b;
                    segments.push([x, y, z, u, v, w].map(|c| rounded(c, 1000.0)));
                    if let Some(feeds) = &mut feeds {
                        feeds.push(m.feed_mm_min);
                    }
                }
                index += 1;
                Ok(())
            },
        )
        .map_err(|error| error.to_string())?;
    }
    let mut preview = json!({"segments":segments,"partial":stride>1});
    if let Some(feeds) = feeds {
        preview["feedMmMin"] = json!(feeds);
    }
    Ok(preview)
}

pub(crate) fn preview_toolpaths(
    planned: &Planned,
    snapshot: &Value,
    through: u64,
) -> Result<Value, String> {
    let mut setups = Vec::new();
    for setup in values(&snapshot["setups"]) {
        let setup_id = setup["id"].as_str().ok_or("setup has no ID")?;
        let mut ids = Vec::new();
        for op in values(&setup["ops"]) {
            if op["enabled"] == true
                && op["status"] == "generated"
                && op["n"].as_u64().is_some_and(|n| n <= through)
            {
                ids.push(op["id"].as_str().ok_or("operation has no ID")?.to_owned());
            }
        }
        setups.push((setup_id.to_owned(), ids));
    }
    let mut bytes = Vec::new();
    write_toolpaths(
        &mut bytes,
        planned,
        &setups,
        display_frame(planned, None)?,
        None,
    )
    .map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

pub(crate) fn write_toolpaths(
    mut writer: impl Write,
    planned: &Planned,
    setups: &[(String, Vec<String>)],
    display: Frame,
    lines: Option<&BTreeMap<String, Vec<Option<u64>>>>,
) -> io::Result<()> {
    writer.write_all(br#"{"ops":["#)?;
    let mut separator = b"".as_slice();
    for (setup, operations) in setups {
        let Some(program) = planned
            .programs
            .iter()
            .find(|program| *setup == program.setup)
        else {
            continue;
        };
        let engine_setup = values(&planned.plan["setups"])
            .iter()
            .find(|entry| entry["id"] == program.setup)
            .ok_or_else(|| io::Error::other("program setup not found"))?;
        let work = Frame::from_setup(engine_setup).map_err(io::Error::other)?;
        let detail = display_detail(program.motions.len());
        for id in operations {
            let motions = match program.operations.iter().find(|range| range.id == *id) {
                Some(range) => program
                    .motions
                    .get(range.start as usize..range.end as usize)
                    .ok_or_else(|| io::Error::other("operation motion range outside program"))?,
                None => &[],
            };
            let op_lines = lines.and_then(|lines| lines.get(id)).map(Vec::as_slice);
            writer.write_all(separator)?;
            write_display_operation(&mut writer, id, motions, op_lines, detail, display, work)?;
            separator = b",";
        }
    }
    writer.write_all(b"]}")
}

#[derive(Serialize)]
struct PlaybackMotion<'a> {
    segments: usize,
    feed: Option<f64>,
    tool: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    arc: Option<PlaybackArc>,
}

#[derive(Serialize)]
struct PlaybackArc {
    center: Vec3,
    normal: Vec3,
    sweep: f64,
}

fn write_display_operation(
    writer: &mut impl Write,
    id: &str,
    motions: &[Motion],
    lines: Option<&[Option<u64>]>,
    detail: usize,
    display: Frame,
    work: Frame,
) -> io::Result<()> {
    let point = |position| display.work(work.model(position));
    let counts = motions
        .iter()
        .map(|motion| display_parts(&motion.curve, detail))
        .collect::<Vec<_>>();
    let strokes = || motions.iter().zip(counts.iter().copied());

    writer.write_all(br#"{"id":"#)?;
    serde_json::to_writer(&mut *writer, id)?;
    writer.write_all(br#","segments":""#)?;
    let base64 = base64::engine::general_purpose::STANDARD;
    for (motion, parts) in strokes() {
        visit_display_chords(&motion.curve, parts, display, work, |start, end| {
            // Each line is exactly 24 bytes, so independent Base64 encoding
            // introduces no padding between consecutive lines.
            let mut raw = [0; 24];
            for (slot, coordinate) in raw.chunks_exact_mut(4).zip(start.into_iter().chain(end)) {
                slot.copy_from_slice(&(coordinate as f32).to_le_bytes());
            }
            let mut encoded = [0; 32];
            base64
                .encode_slice(raw, &mut encoded)
                .expect("24 bytes encode to 32 Base64 bytes");
            writer.write_all(&encoded)
        })?;
    }
    writer.write_all(br#"","kinds":"#)?;
    serde_json::Serializer::new(&mut *writer).collect_seq(strokes().flat_map(
        |(motion, parts)| {
            let kind = match motion.kind {
                MoveKind::Rapid | MoveKind::Shift => "rapid",
                MoveKind::Lead | MoveKind::Link | MoveKind::Retract => "lead",
                MoveKind::Plunge => "plunge",
                _ => "cut",
            };
            std::iter::repeat_n(kind, parts)
        },
    ))?;
    writer.write_all(br#","feedMmMin":"#)?;
    serde_json::Serializer::new(&mut *writer).collect_seq(
        strokes().flat_map(|(motion, parts)| std::iter::repeat_n(motion.feed_mm_min, parts)),
    )?;
    writer.write_all(br#","lineMap":"#)?;
    serde_json::Serializer::new(&mut *writer).collect_seq(counts.iter().enumerate().flat_map(
        |(index, &parts)| {
            let line = lines.and_then(|map| map.get(index)).copied().flatten();
            std::iter::repeat_n(line, parts)
        },
    ))?;
    writer.write_all(br#","motions":"#)?;
    serde_json::Serializer::new(&mut *writer).collect_seq(strokes().map(|(motion, parts)| {
        let arc = match &motion.curve {
            Curve::Arc {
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
            } => Some(PlaybackArc {
                center: point(*center),
                normal: display.direction(work.rows[plane.axes()[2]]),
                sweep: *sweep_rad,
            }),
            Curve::Line { .. } => None,
        };
        PlaybackMotion {
            segments: parts,
            feed: motion.feed_mm_min,
            tool: &motion.tool,
            arc,
        }
    }))?;
    writer.write_all(br#","toolAxis":"#)?;
    serde_json::to_writer(&mut *writer, &display.direction(work.rows[2]))?;
    writer.write_all(b"}")
}

fn visit_display_chords(
    curve: &Curve,
    parts: usize,
    display: Frame,
    work: Frame,
    mut visit: impl FnMut(Vec3, Vec3) -> io::Result<()>,
) -> io::Result<()> {
    let point = |p| display.work(work.model(p));
    let mut start = point(curve.start());
    if parts > 1 {
        let prepared = curve.prepare(0.09).map_err(io::Error::other)?;
        for part in 1..parts {
            let end = point(
                prepared
                    .position(part as f64 / parts as f64)
                    .map_err(io::Error::other)?,
            );
            visit(start, end)?;
            start = end;
        }
    }
    visit(start, point(curve.end()))
}

fn display_detail(motions: usize) -> usize {
    // A display budget per setup for the extra chords of arcs and helices.
    // Linear moves and the analytic playback records are retained at any size.
    (100_000 / motions.max(1)).max(1)
}

fn display_parts(curve: &Curve, detail: usize) -> usize {
    let fine = fine_display_parts(curve);
    if fine <= detail {
        return fine;
    }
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
            let chords = |tolerance: f64, max_angle: f64| {
                let span = 2. * (1. - (tolerance / radius).min(1.)).acos();
                (sweep_rad.abs() / span.min(max_angle))
                    .ceil()
                    .clamp(1., 4096.) as usize
            };
            let coarse = chords(0.25, std::f64::consts::FRAC_PI_2);
            fine.min(detail.max(coarse))
        }
    }
}

#[cfg(test)]
mod toolpath_tests {
    use super::*;
    use camlib::motion::Plane;

    #[test]
    fn dense_geometry_reduces_chords_and_preserves_motion_playback() {
        let frame = Frame {
            origin: [0.; 3],
            rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        };
        let arc = Curve::Helix {
            start: [10., 0., 0.],
            end: [-10., 0., -2.],
            center: [0.; 3],
            plane: Plane::Xy,
            sweep_rad: std::f64::consts::PI,
        };
        let detail = display_detail(456_000);
        let parts = display_parts(&arc, detail);
        assert!(parts < display_parts(&arc, display_detail(2)));
        assert!(10. * (1. - (std::f64::consts::PI / (2. * parts as f64)).cos()) <= 0.25);
        let motions = [
            Motion {
                id: 1,
                operation: "adaptive".into(),
                tool: "T1".into(),
                kind: MoveKind::Cut,
                curve: arc,
                feed_mm_min: Some(750.),
            },
            Motion {
                id: 2,
                operation: "adaptive".into(),
                tool: "T1".into(),
                kind: MoveKind::Rapid,
                curve: Curve::Line {
                    start: [-10., 0., -2.],
                    end: [-10., 0., 5.],
                },
                feed_mm_min: None,
            },
        ];
        let mut bytes = Vec::new();
        write_display_operation(
            &mut bytes,
            "adaptive",
            &motions,
            Some(&[Some(77), None]),
            detail,
            frame,
            frame,
        )
        .unwrap();
        let op: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(op["id"], "adaptive");
        assert_eq!(op["toolAxis"], json!([0., 0., 1.]));
        let kinds = op["kinds"].as_array().unwrap();
        assert_eq!(kinds.len(), parts + 1);
        assert_eq!(kinds[parts], "rapid");
        let lines = op["lineMap"].as_array().unwrap();
        assert_eq!(lines.len(), parts + 1);
        assert!(lines[..parts].iter().all(|line| *line == 77));
        assert_eq!(lines[parts], Value::Null);
        let feeds = op["feedMmMin"].as_array().unwrap();
        assert_eq!(feeds.len(), parts + 1);
        assert!(feeds[..parts].iter().all(|feed| *feed == 750.));
        assert_eq!(feeds[parts], Value::Null);
        let playback = op["motions"].as_array().unwrap();
        assert_eq!(playback.len(), motions.len());
        assert_eq!(playback[0]["segments"], parts);
        assert_eq!(playback[0]["feed"], 750.);
        assert_eq!(playback[0]["tool"], "T1");
        assert_eq!(playback[0]["arc"]["normal"], json!([0., 0., 1.]));
        assert_eq!(playback[0]["arc"]["sweep"], std::f64::consts::PI);
        assert_eq!(
            playback[1],
            json!({"segments": 1, "feed": null, "tool": "T1"})
        );
        let raw = base64::engine::general_purpose::STANDARD
            .decode(op["segments"].as_str().unwrap())
            .unwrap();
        assert_eq!(raw.len(), (parts + 1) * 24);
        let position = |offset: usize| {
            std::array::from_fn(|i| {
                let axis = offset + i * 4;
                f32::from_le_bytes(raw[axis..axis + 4].try_into().unwrap())
            })
        };
        assert_eq!(position(0), [10., 0., 0.]);
        assert_eq!(position(parts * 24 - 12), [-10., 0., -2.]);
        assert_eq!(position(parts * 24), [-10., 0., -2.]);
        assert_eq!(position(parts * 24 + 12), [-10., 0., 5.]);
    }
}

/// Resolve an engine motion ID to the zero-based index in the full display stream.
pub(crate) fn display_move_index(planned: &Planned, setup: &str, motion: u64) -> Option<usize> {
    let mut index = 0;
    for program in &planned.programs {
        let detail = display_detail(program.motions.len());
        for item in &program.motions {
            if program.setup == setup && item.id == motion {
                return Some(index);
            }
            index += display_parts(&item.curve, detail);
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

pub(crate) fn setup_model_point(planned: &Planned, setup: &str, xyz: Vec3) -> Option<Vec3> {
    Some(display_frame(planned, Some(setup)).ok()?.model(xyz))
}

/// Translate a setup-local verification witness into the viewport's work frame.
pub(crate) fn display_point(planned: &Planned, setup: &str, xyz: Vec3) -> Option<Vec3> {
    display_model_point(planned, setup_model_point(planned, setup, xyz)?)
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
