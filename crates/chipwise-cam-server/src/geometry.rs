//! Display geometry from the STEP mesh and canonical part-frame toolpaths.
//!
//! Cycles show their intended hole depth. The preview omits unresolved
//! reposition requests and post line attribution. Use the simulator for the
//! expanded moves and replay timing.

use base64::Engine;
use chipwise_cam::{Bounds, Operation, Part, Planned, Stock, bodies::BodyMesh};
use chipwise_geom::{Aabb3, Curve3, Point3};
use chipwise_toolpath::{Feed, MoveKind, Span, Toolpath};
use serde::{Deserialize, Serialize, Serializer, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{self, Write},
    sync::atomic::AtomicBool,
};

use crate::presentation::rounded;

use chipwise::frame::dot;
pub(crate) use chipwise::frame::{Frame, Vec3, setup_frame as display_frame};
pub use chipwise::mesh::{WorkFrameMesh, work_frame_mesh};
use chipwise::mesh::{face_triangles, part_indices, part_positions, position};

fn read<T: DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    T::deserialize(value).map_err(|error| format!("{label}: {error}"))
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// Kinds of the generic picks every part has: a single face, and one edge.
pub(crate) const FACE: &str = "face";
pub(crate) const EDGE: &str = "edge";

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

pub(crate) fn machining_features(part: &Part) -> impl Iterator<Item = (&Value, &str)> {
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

pub(crate) use chipwise::program::plan_setup as display_setup;

/// The setup a view is drawn in; with no setup planned yet (an empty job),
/// the model's own frame.
fn shown_setup<'a>(
    planned: &'a Planned,
    setup: Option<&str>,
    model: &'a Value,
) -> Result<&'a Value, String> {
    let none = planned.plan["setups"].as_array().is_none_or(Vec::is_empty);
    if setup.is_none() && none {
        return Ok(model);
    }
    display_setup(planned, setup)
}

fn model_frame() -> Value {
    json!({"origin_model":[0.0, 0.0, 0.0], "rotation":[[1, 0, 0], [0, 1, 0], [0, 0, 1]]})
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

fn edge_polylines(part: &Part) -> impl Iterator<Item = Result<Vec<Vec3>, String>> + '_ {
    values(&part.mesh["edges"])
        .iter()
        .map(|edge| values(edge).chunks_exact(3).map(position).collect())
}

pub(crate) fn mesh(
    part: &Part,
    planned: &Planned,
    selection: &chipwise_cam::bodies::BodySelection,
    what: &str,
    setup: Option<&str>,
) -> Result<Vec<u8>, String> {
    let model = model_frame();
    let setup = shown_setup(planned, setup, &model)?;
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
                face_ids
                    .get_mut(start..start + count)
                    .ok_or("face range outside STEP mesh")?
                    .fill(Some(face_id(index)));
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
        // Every body of the file the job does not machine, one mesh each,
        // named by its body ID.
        "bodies" => {
            for body in chipwise_cam::bodies::bodies(part) {
                if selection.machines(&body) {
                    continue;
                }
                let (points, indices) = chipwise_cam::bodies::triangles(part, &body);
                let vertices: Vec<_> = points.into_iter().map(|point| frame.work(point)).collect();
                glb.triangles(&vertices, &indices, None, json!({"bodyId": body.id}))?;
            }
        }
        "stock" => {
            if let Stock::Mesh { mesh, .. } = &planned.job.stock {
                glb.body(mesh, frame, Value::Null)?;
            } else {
                let bounds = read(&setup["stock"], "work stock bounds")?;
                glb.box_mesh(bounds, Value::Null)?;
            }
        }
        "fixtures" => {
            for fixture in values(&setup["fixtures"]) {
                // A chuck's jaws are drawn with its cylinder.
                if !fixture["partOf"].is_null() {
                    continue;
                }
                let extras = json!({
                    "fixtureId": fixture["id"],
                    "name": fixture["label"],
                    "kind": fixture["kind"],
                    "appliesTo": fixture["appliesTo"],
                });
                if fixture["kind"] == "mesh" {
                    let body = read(&fixture["mesh_model"], "fixture body")?;
                    glb.body(&body, frame, extras)?;
                    continue;
                }
                if let Some(centre) = fixture.get("liveCentre") {
                    let centre: chipwise_cam::fixtures::LiveCentre = read(centre, "live centre")?;
                    let (points, triangles) = centre.mesh();
                    glb.triangles(&points, triangles.as_flattened(), None, extras)?;
                    continue;
                }
                let cylinder = &fixture["cylinder"];
                if cylinder.is_object() {
                    glb.cylinder_mesh(
                        read(&cylinder["start"], "fixture cylinder start")?,
                        read(&cylinder["end"], "fixture cylinder end")?,
                        read(&cylinder["radius"], "fixture cylinder radius")?,
                        extras,
                    )?;
                } else {
                    glb.box_mesh(read(fixture, "resolved fixture bounds")?, extras)?;
                }
            }
        }
        _ => return Err("mesh what must be part, bodies, stock or fixtures".into()),
    }
    glb.finish()
}

/// The bore itself has no triangles across its mouth. Give the workbench
/// the unrounded opening in the same frame as its pick ray. Keep the wall
/// and any larger seats available as ordinary face picks.
fn hole_opening(record: &Value, frame: Frame) -> Option<Value> {
    let mut entry = record;
    let mut axis = frame.direction(serde_json::from_value(record.get("axis")?.clone()).ok()?);
    if axis[2] > 0.
        && let Some(reverse) = record.get("reverse_entry")
    {
        entry = reverse;
        axis = frame.direction(serde_json::from_value(entry.get("axis")?.clone()).ok()?);
    }
    let mouth = frame.work(serde_json::from_value(entry.get("location")?.clone()).ok()?);
    let length = dot(axis, axis).sqrt();
    let radius = record["diameter"].as_f64()? / 2.;
    if length == 0. || !length.is_finite() || radius <= 0. {
        return None;
    }
    let axis = axis.map(|x| x / length);
    // The record starts at the outer seat. The displayed diameter and
    // depth belong to the pilot, starting at the innermost shoulder.
    let offset = chipwise_cam::plan::pilot_offset_mm(entry).ok()?;
    let center: Vec3 = std::array::from_fn(|i| mouth[i] + axis[i] * offset);
    let exit = record["depth"]
        .as_f64()
        .filter(|&depth| record["bottom"] == "through" && depth > 0.)
        .map(|depth| -> Vec3 { std::array::from_fn(|i| center[i] + axis[i] * depth) });
    // Keep axial length and distance from the outer rim distinct even
    // when the bore is oblique to, or reversed in, the active setup.
    let recess = (offset > 0.).then_some(offset);
    Some(json!({"center":center,"axis":axis,"radius":radius,"exit":exit,"recess":recess}))
}

pub(crate) fn features(
    part: &Part,
    planned: &Planned,
    setup: Option<&str>,
) -> Result<Value, String> {
    let model = model_frame();
    let setup = shown_setup(planned, setup, &model)?;
    let frame = Frame::from_setup(setup)?;
    let hole_edge_labels = &setup["hole_edge_labels"];
    let hole_edge_diameters = &setup["hole_edge_diameters"];
    let outer_top_edges = values(&setup["outer_top_edge_ids"]);
    let exterior_contour = &setup["exterior_contour"];
    let vertices = part_positions(part)?;
    let top = vertices
        .iter()
        .map(|point| frame.work(*point)[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let mut top_faces = BTreeSet::new();
    let seats = chipwise_cam::authoring::split_countersinks(part);
    let wrapped = chipwise_cam::authoring::wrapped_ends(part);
    let cylinders = chipwise_cam::authoring::split_cylinders(part, frame.rows[2]);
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
        let mut tags = Vec::new();
        if is_top {
            tags.push("top");
        }
        if values(&exterior_contour["faces"])
            .iter()
            .any(|id| *id == index)
        {
            tags.push("outer-wall");
        }
        // Which way a flat face looks in this setup, so a pick list can
        // refuse a wall where it takes floors, and a wall never reads as a
        // level at its middle height.
        let plane = face["kind"] == "plane";
        let facing = match normal[2] {
            _ if !plane => "curved",
            z if z > 0.999 => "up",
            z if z < -0.999 => "down",
            z if z.abs() < 0.001 => "upright",
            _ => "sloped",
        };
        let name = if facing == "upright" {
            "Wall face"
        } else {
            face_name(face)
        };
        let mut row = json!({
            "id":id, "kind":FACE, "name":name, "faces":[id], "z":rounded(centroid[2], 100.),
            "looks":facing, "shape":face["kind"],
            // Both in the setup frame, at STEP analysis precision. The
            // rounded display height cannot distinguish nearby planes.
            "normal":plane.then_some(normal), "planePoint":plane.then_some(centroid),
            // A cylinder's radius, or a fillet's (a torus's minor radius):
            // a corner radius or diameter can be read off it.
            "radius":face["radius"].as_f64().filter(|radius| *radius > 0.0).map(|radius| rounded(radius, 1000.)),
            "adjacent":values(&part.mesh["face_adjacency"][index]),
            "tags":tags,
        });
        if !plane {
            row["centroid"] = json!(centroid);
        }
        if let Some(torus) = part.mesh["face_tori"][index].as_array() {
            row["surfaceKey"] = json!(format!("torus:{torus:?}"));
        }
        if let Some(ends) = wrapped.get(&index) {
            row["wrappedEnds"] =
                json!({"faces":ends.faces.map(face_id), "diameter": ends.diameter_mm});
        }
        if let Some(patch) = seats.get(&index) {
            row["seat"] = json!({"group":patch.group, "degrees":patch.degrees});
        }
        if let Some(patch) = cylinders.get(&index) {
            row["cylinder"] = json!({"group":patch.group, "degrees":patch.degrees});
        }
        // Expose only complete B-rep wires. Legacy meshes without wire data
        // still support single edges through their vertex incidence.
        if let Ok(chains) = part.face_chains(index) {
            row["wires"] = json!(chains.into_iter().map(|c| c.edges).collect::<Vec<_>>());
            row["outerWireCount"] = json!(part.face_outer_wire_count(index));
        }
        result.push(row);
    }
    let threaded: BTreeSet<_> = chipwise_cam::verification::threaded_holes(part)
        .into_iter()
        .map(|hole| hole.feature)
        .collect();
    for (feature, kind) in machining_features(part) {
        let face_numbers: Vec<usize> = read(&feature["faces"], "recognised feature faces")?;
        let record = &feature["record"];
        let z = ["location", "center", "origin", "at"]
            .into_iter()
            .find_map(|key| read(&record[key], key).ok())
            .map(|point| frame.work(point)[2]);
        let opening = (kind == "hole")
            .then(|| hole_opening(record, frame))
            .flatten();
        // STEP recognition often names only the walls. Keep those references
        // intact and expose the incident floor separately for floor picks.
        let floor = chipwise_cam::authoring::pocket_floor(part, feature)
            .filter(|floor| !floor.faces.is_empty());
        let z = opening.as_ref().and_then(|o| o["center"][2].as_f64()).or(z);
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
        let hole_kinds = (kind == "hole").then(|| {
            use chipwise_cam::spec::targets::HoleKind;
            let mut kinds = Vec::new();
            if record["cbore"].is_object()
                || record["spotface"].is_object()
                || !values(&record["outer_steps"]).is_empty()
                || record["reverse_entry"].is_object()
            {
                kinds.push(HoleKind::Stepped);
            }
            if feature["id"]
                .as_str()
                .is_some_and(|id| threaded.contains(id))
            {
                kinds.push(HoleKind::Threaded);
            }
            kinds
        });
        result.push(json!({
            "id":feature["id"], "kind":kind, "name":feature["description"], "holeKinds":hole_kinds,
            "faces":face_numbers.into_iter().map(face_id).collect::<Vec<_>>(),
            "floorFaces":floor.as_ref().map(|p|p.faces.iter().map(|&i|face_id(i as usize)).collect::<Vec<_>>()),
            "floorNormal":floor.map(|p|p.outward),
            "z":z.map(|value| rounded(value, 100.)), "size":size,
            "dia":length("diameter"), "depth":length("depth"), "tags":tags,
            // A hole's axis in the model frame: picks keep to holes along the tool.
            "axis":record.get("axis"),
            "opening":opening,
        }));
    }
    let edge_faces = part.edge_faces()?;
    for (index, (polyline, neighbors)) in edge_polylines(part).zip(edge_faces).enumerate() {
        let polyline = polyline?;
        if polyline.len() < 2 {
            continue;
        }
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
        if values(&exterior_contour["edges"])
            .iter()
            .any(|id| *id == native_id)
        {
            tags.push("contour-edge");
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
            "id":edge_id(index), "kind":EDGE, "name":name, "z":z, "size":length,
            "dia":hole_edge_diameters[&native_id], "faces":neighbors.into_iter().map(face_id).collect::<Vec<_>>(),
            "axialRim":part.mesh["chamfer_edges"][index]["circle"].is_object(),
            "vertices":part.mesh["edge_vertices"][index],
            "points":polyline.into_iter().map(|p| frame.work(p)).collect::<Vec<_>>(),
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
    if op.kind != chipwise_cam::spec::targets::EDGE_CHAMFER || !op.enabled {
        return Vec::new();
    }
    let mut notes = BTreeSet::new();
    let witnesses = values(&outcome["chamfer_notes"]);
    for witness in witnesses {
        if let (Some(edge), Some(reason)) = (
            witness["edge"].as_str().filter(|id| !id.is_empty()),
            witness["message"].as_str(),
        ) {
            let status = if matches!(outcome["status"].as_str(), Some("generated" | "planned")) {
                "limited"
            } else {
                "deferred"
            };
            notes.insert((format!("edge-{edge}"), status, reason.to_owned()));
        }
    }
    let has_witnesses = !notes.is_empty();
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
                if let Some(reason) = reason
                    && !(has_witnesses && outcome["reason"].as_str() == Some(reason))
                {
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
    fn pick_openings_follow_the_display_frame_and_only_through_bores_have_an_exit() {
        let frame = Frame {
            origin: [5., 10., 20.],
            rows: [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]],
        };
        let mut hole = json!({"location":[7,13,24], "axis":[0,0,-2],
            "diameter":3.125, "depth":7.25, "bottom":"blind"});
        let disk = hole_opening(&hole, frame).unwrap();
        assert_eq!(disk["center"], json!([3., 4., 2.]));
        assert_eq!(disk["axis"], json!([0., -1., 0.]));
        assert_eq!(disk["radius"], 1.5625);
        assert!(disk["exit"].is_null());
        assert!(disk["recess"].is_null());
        hole["bottom"] = json!("through");
        assert_eq!(
            hole_opening(&hole, frame).unwrap()["exit"],
            json!([3., -3.25, 2.])
        );
        hole["cbore"] = json!({"diameter":6., "depth":1.25});
        hole["outer_steps"] = json!([{"diameter":8., "depth":0.75}]);
        let pilot = hole_opening(&hole, frame).unwrap();
        assert_eq!(pilot["center"], json!([3., 2., 2.]));
        assert_eq!(pilot["exit"], json!([3., -5.25, 2.]));
        assert_eq!(pilot["radius"], 1.5625);
        assert_eq!(pilot["recess"], 2.0);
        hole["axis"] = json!([1., 0., 0.]);
        let reversed = hole_opening(&hole, frame).unwrap();
        assert_eq!(reversed["center"], json!([3., 4., 4.]));
        assert_eq!(reversed["exit"], json!([3., 4., 11.25]));
        assert_eq!(reversed["recess"], 2.0);
        hole["reverse_entry"] = json!({"location":[18.75,13.,24.],
            "axis":[-1.,0.,0.],"outer_steps":[{"diameter":9.,"depth":2.5}]});
        let back = hole_opening(&hole, frame).unwrap();
        assert_eq!(back["center"], reversed["exit"]);
        assert_eq!(back["exit"], reversed["center"]);
        assert_eq!(back["axis"], json!([0., 0., -1.]));
        assert_eq!(back["recess"], 2.5);
        hole["axis"] = json!([0, 0, 0]);
        assert!(hole_opening(&hole, frame).is_none());
    }

    #[test]
    fn assembly_mesh_views_keep_the_drilled_plate_and_its_placement() {
        use chipwise_cam::{Job, Planner, Setup, analyse_step, bodies, engine::NextRegistry};

        let part = analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/instances-assembly.step"
        ))
        .unwrap();
        let twin = bodies::bodies(&part)
            .into_iter()
            .find(|b| b.product == Some(bodies::product(&part)))
            .unwrap();
        let mut job = Job {
            setups: vec![Setup::default()],
            ..Job::default()
        };
        job.bodies.fixture = Some(twin.id);
        let mut plan = Planner::default()
            .outline(&part, job, &NextRegistry::default())
            .unwrap();
        let setup = display_setup(&plan, None).unwrap();
        let frame = Frame::from_setup(setup).unwrap();
        let id = setup["fixtures"][0]["id"].clone();
        let body = plan.job.fixtures.boxes()[0].mesh.clone().unwrap();
        // Exercise the stock view of the same placed shape, without
        // planning a cut from a blank that sits next to the target.
        plan.job.stock = Stock::Mesh {
            mesh: body.clone(),
            authored: Box::new(Stock::default()),
        };
        for what in ["fixtures", "stock"] {
            let bytes = mesh(&part, &plan, &plan.job.bodies, what, None).unwrap();
            let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
            let doc: Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
            let primitive = &doc["meshes"][0]["primitives"][0];
            if what == "fixtures" {
                assert_eq!(primitive["extras"]["fixtureId"], id);
                assert_eq!(primitive["extras"]["kind"], "mesh");
            }
            let accessors = &doc["accessors"];
            let indices = &accessors[primitive["indices"].as_u64().unwrap() as usize];
            assert_eq!(indices["count"], body.triangles.len() * 3);
            assert!(body.triangles.len() > 12, "the plate has drilled holes");
            let points = &accessors[primitive["attributes"]["POSITION"].as_u64().unwrap() as usize];
            assert_eq!(points["min"], json!(frame.work([30., -15., 0.])));
            assert_eq!(points["max"], json!(frame.work([70., 15., 10.])));
        }
    }

    /// A chuck is drawn as a closed round cylinder keyed by its fixture ID.
    #[test]
    fn a_fixture_cylinder_is_drawn_round() {
        let mut glb = Glb::default();
        glb.cylinder_mesh(
            [0.0, 0.0, 0.0],
            [50.0, 0.0, 0.0],
            10.0,
            json!({"fixtureId":"chuck"}),
        )
        .unwrap();
        let bytes = glb.finish().unwrap();
        let length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let document: Value = serde_json::from_slice(&bytes[20..20 + length]).unwrap();
        assert!(
            document.to_string().contains("\"fixtureId\":\"chuck\""),
            "{document}"
        );
        let positions = &document["accessors"][0];
        let close = |value: &Value, want: [f64; 3]| {
            (0..3).all(|i| (value[i].as_f64().unwrap() - want[i]).abs() < 1e-4)
        };
        assert!(close(&positions["min"], [0.0, -10.0, -10.0]), "{positions}");
        assert!(close(&positions["max"], [50.0, 10.0, 10.0]), "{positions}");
        assert!(glb_cylinder_refuses_zero_length());
    }

    fn glb_cylinder_refuses_zero_length() -> bool {
        Glb::default()
            .cylinder_mesh([1.0; 3], [1.0; 3], 5.0, Value::Null)
            .is_err()
    }

    #[test]
    fn spline_preview_displays_the_curve_with_feed_and_kind() {
        use chipwise_geom::{Point3, Unit3};
        use chipwise_toolpath::{CubicSpline, OpId, ToolId};

        let path = Toolpath {
            op: OpId("shape".into()),
            tool: ToolId("T1".into()),
            spans: vec![Span::Spline {
                axis: Unit3::Z,
                curve: CubicSpline::new([
                    Point3::ZERO,
                    Point3::new(2.0, 8.0, 0.0),
                    Point3::new(8.0, 8.0, 0.0),
                    Point3::new(10.0, 0.0, 0.0),
                ])
                .unwrap(),
                kind: MoveKind::Link,
                feed: Feed::PerMinute(240.0),
                tag: Default::default(),
            }],
            tolerance: Default::default(),
        };
        let mut encoded = Vec::new();
        write_display_operation(
            &mut encoded,
            &path,
            Frame {
                origin: [0.0; 3],
                rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            },
        )
        .unwrap();
        let preview: Value = serde_json::from_slice(&encoded).unwrap();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(preview["segments"].as_str().unwrap())
            .unwrap();
        let coordinates: Vec<_> = raw
            .chunks_exact(4)
            .map(|coordinate| f32::from_le_bytes(coordinate.try_into().unwrap()))
            .collect();
        assert_eq!(&coordinates[..3], &[0.0, 0.0, 0.0]);
        assert_eq!(&coordinates[coordinates.len() - 3..], &[10.0, 0.0, 0.0]);
        assert!(coordinates.chunks_exact(3).any(|p| p == [5.0, 6.0, 0.0]));
        assert!(
            preview["kinds"]
                .as_array()
                .unwrap()
                .iter()
                .all(|kind| kind == "lead")
        );
        assert!(
            preview["motions"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["feed"] == 240.0 && m["move"] == "link")
        );
    }

    #[test]
    fn built_operations_carry_their_result_and_a_refusal_has_no_path() {
        use chipwise_geom::{Curve3, Point3, Unit3};
        use chipwise_toolpath::{Move, OpId, ToolId};

        let path = Toolpath {
            op: OpId("made".into()),
            tool: ToolId("T1".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![Move {
                    curve: Curve3::line(Point3::ZERO, Point3::X).unwrap(),
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(100.0),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        let frame = Frame {
            origin: [0.0; 3],
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        };
        let errors = json!({"errors":[{"text":"Holder hits stock"}]});
        let refused = json!({"refused":true, "errors":[{"text":"No pass reaches material"}]});
        let mut encoded = Vec::new();
        write_built_toolpaths(
            &mut encoded,
            [
                ("made", frame, Some(&path), &errors),
                ("refused", frame, None, &refused),
            ],
        )
        .unwrap();
        let built: Value = serde_json::from_slice(&encoded).unwrap();
        let [made, refused_op] = built["ops"].as_array().unwrap().as_slice() else {
            panic!("{built}");
        };
        assert_eq!(made["id"], "made");
        assert!(made["segments"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(made["errors"], errors["errors"]);
        assert!(made.get("refused").is_none());
        assert_eq!(
            *refused_op,
            json!({"id":"refused", "refused":true, "errors":[{"text":"No pass reaches material"}]})
        );
    }

    #[test]
    fn entries_links_and_retracts_display_as_leads_and_keep_their_move_type() {
        use chipwise_geom::{Point3, Unit3};
        use chipwise_toolpath::{Move, OpId, ToolId};

        let kinds = [
            (MoveKind::Rapid, "rapid", "rapid"),
            (MoveKind::Lead, "lead", "lead"),
            (MoveKind::Plunge, "plunge", "plunge"),
            (MoveKind::Ramp, "lead", "ramp"),
            (MoveKind::Cut, "cut", "cut"),
            (MoveKind::Link, "lead", "link"),
            (MoveKind::Retract, "lead", "retract"),
        ];
        let moves = kinds
            .iter()
            .enumerate()
            .map(|(index, &(kind, ..))| Move {
                curve: Curve3::Line {
                    from: Point3::new(index as f64, 0.0, 0.0),
                    to: Point3::new(index as f64 + 1.0, 0.0, 0.0),
                },
                kind,
                feed: Feed::PerMinute(100.0 + index as f64),
                tag: Default::default(),
            })
            .collect();
        let path = Toolpath {
            op: OpId("shape".into()),
            tool: ToolId("T1".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
            tolerance: Default::default(),
        };
        let mut encoded = Vec::new();
        write_display_operation(
            &mut encoded,
            &path,
            Frame {
                origin: [0.0; 3],
                rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            },
        )
        .unwrap();
        let preview: Value = serde_json::from_slice(&encoded).unwrap();
        let shown: Vec<_> = values(&preview["kinds"])
            .iter()
            .map(|kind| kind.as_str().unwrap())
            .collect();
        assert_eq!(shown, kinds.map(|(_, shown, _)| shown));
        let played: Vec<_> = values(&preview["motions"])
            .iter()
            .map(|motion| motion["move"].as_str().unwrap())
            .collect();
        assert_eq!(played, kinds.map(|(.., played)| played));
    }

    #[test]
    fn chamfer_witness_stays_on_its_source_edge() {
        let reason = "Linking: No admissible lead-out leaves this piece.";
        let op = serde_json::from_value(json!({
            "kind":"edge_chamfer",
            "readouts":{"chamferNotes":[{"edge":"16","message":"old result"}]}
        }))
        .unwrap();
        let notes = chamfer_edge_notes(
            &json!({"edge_ids":["15","16"]}),
            &op,
            &json!({"status":"skipped","reason":reason,
                "chamfer_notes":[{"edge":"15","message":reason}]}),
        );
        assert_eq!(
            notes,
            vec![json!({"id":"edge-15","status":"deferred","reason":reason})]
        );
    }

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

pub(crate) fn write_toolpaths(
    mut writer: impl Write,
    planned: &Planned,
    setups: &[(String, Vec<String>)],
    display: Frame,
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
        for id in operations {
            let Some(path) = program.toolpaths.iter().find(|path| path.op.0 == *id) else {
                continue;
            };
            writer.write_all(separator)?;
            write_display_operation(&mut writer, path, display)?;
            separator = b",";
        }
    }
    writer.write_all(b"]}")
}

/// Toolpaths planned so far for a revision still being planned, each in its
/// own setup's work frame, in the same shape as [write_toolpaths].
/// Each made operation as a display operation with the fields of `result`
/// added; a refused one is its id and `result` alone.
pub(crate) fn write_built_toolpaths<'a>(
    mut writer: impl Write,
    paths: impl IntoIterator<Item = (&'a str, Frame, Option<&'a Toolpath>, &'a Value)>,
) -> io::Result<()> {
    writer.write_all(br#"{"ops":["#)?;
    for (k, (op, frame, path, result)) in paths.into_iter().enumerate() {
        if k > 0 {
            writer.write_all(b",")?;
        }
        let mut fields = result.as_object().cloned().unwrap_or_default();
        fields.insert("id".into(), op.into());
        match path {
            Some(path) => {
                // The display operation is an object: its closing brace
                // makes way for the result's fields.
                let mut display = Vec::new();
                write_display_operation(&mut display, path, frame)?;
                display.pop();
                writer.write_all(&display)?;
                for (key, value) in fields.iter().filter(|(key, _)| *key != "id") {
                    writer.write_all(b",")?;
                    serde_json::to_writer(&mut writer, key)?;
                    writer.write_all(b":")?;
                    serde_json::to_writer(&mut writer, value)?;
                }
                writer.write_all(b"}")?;
            }
            None => serde_json::to_writer(&mut writer, &fields)?,
        }
    }
    writer.write_all(b"]}")
}

#[derive(Serialize)]
struct PlaybackMotion<'a> {
    segments: usize,
    /// Move type, one of the names in chipwise_sim::playback::MOVE_TYPES.
    #[serde(rename = "move")]
    move_type: &'static str,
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

fn display_curves(path: &Toolpath) -> io::Result<Vec<(Curve3, MoveKind, Feed)>> {
    let mut curves = Vec::new();
    for span in &path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                curves.extend(
                    moves
                        .iter()
                        .map(|movement| (movement.curve, movement.kind, movement.feed)),
                );
            }
            Span::Simultaneous { samples, .. } => {
                curves.extend(samples.windows(2).map(|pair| {
                    let curve = Curve3::Line {
                        from: pair[0].tip,
                        to: pair[1].tip,
                    };
                    (curve, pair[1].kind, pair[1].feed)
                }));
            }
            Span::Spline {
                curve, kind, feed, ..
            } => {
                // Use the same 0.05 mm geometric target as the arc preview.
                let polyline = curve.linearize(0.05).map_err(io::Error::other)?;
                curves.extend(polyline.points.windows(2).map(|pair| {
                    (
                        Curve3::Line {
                            from: pair[0],
                            to: pair[1],
                        },
                        *kind,
                        *feed,
                    )
                }));
            }
            Span::Cycle { axis, cycle, holes } => {
                curves.extend(holes.iter().map(|hole| {
                    let curve = Curve3::Line {
                        from: hole.top,
                        to: hole.top - axis.get() * hole.depth,
                    };
                    (curve, MoveKind::Plunge, cycle.feed)
                }));
            }
            Span::Event(_) | Span::Reposition { .. } => {}
        }
    }
    Ok(curves)
}

fn write_display_operation(
    writer: &mut impl Write,
    path: &Toolpath,
    display: Frame,
) -> io::Result<()> {
    let point = |position: chipwise_geom::Point3| display.work(position.to_array());
    let curves = display_curves(path)?;
    let detail = (100_000 / curves.len().max(1)).max(1);
    let counts = curves
        .iter()
        .map(|(curve, _, _)| display_parts(curve, detail))
        .collect::<Vec<_>>();
    let strokes = || curves.iter().zip(counts.iter().copied());
    writer.write_all(br#"{"id":"#)?;
    serde_json::to_writer(&mut *writer, &path.op.0)?;
    writer.write_all(br#","segments":""#)?;
    let base64 = base64::engine::general_purpose::STANDARD;
    for ((curve, _, _), parts) in strokes() {
        let mut start = point(curve.start());
        let length = curve.length();
        for part in 1..=parts {
            let end = point(curve.point_at(length * part as f64 / parts as f64));
            // Each line is exactly 24 bytes, so consecutive chunks have no padding.
            let mut raw = [0; 24];
            for (slot, coordinate) in raw.chunks_exact_mut(4).zip(start.into_iter().chain(end)) {
                slot.copy_from_slice(&(coordinate as f32).to_le_bytes());
            }
            let mut encoded = [0; 32];
            base64
                .encode_slice(raw, &mut encoded)
                .expect("24 bytes encode to 32 Base64 bytes");
            writer.write_all(&encoded)?;
            start = end;
        }
    }
    writer.write_all(br#"","kinds":"#)?;
    serde_json::Serializer::new(&mut *writer).collect_seq(strokes().flat_map(
        |((_, kind, _), parts)| {
            let kind = match kind {
                MoveKind::Rapid => "rapid",
                MoveKind::Lead | MoveKind::Ramp | MoveKind::Link | MoveKind::Retract => "lead",
                MoveKind::Plunge => "plunge",
                MoveKind::Cut => "cut",
            };
            std::iter::repeat_n(kind, parts)
        },
    ))?;
    writer.write_all(br#","lineMap":"#)?;
    serde_json::Serializer::new(&mut *writer)
        .collect_seq(std::iter::repeat_n(None::<u64>, counts.iter().sum()))?;
    writer.write_all(br#","motions":"#)?;
    serde_json::Serializer::new(&mut *writer).collect_seq(strokes().map(
        |((curve, kind, feed), parts)| {
            let arc = match curve {
                Curve3::Arc { center, normal, .. } | Curve3::Helix { center, normal, .. } => {
                    curve.sweep().map(|sweep| PlaybackArc {
                        center: point(*center),
                        normal: display.direction(normal.get().to_array()),
                        sweep,
                    })
                }
                Curve3::Line { .. } => None,
            };
            PlaybackMotion {
                segments: parts,
                move_type: match kind {
                    MoveKind::Rapid => "rapid",
                    MoveKind::Lead => "lead",
                    MoveKind::Plunge => "plunge",
                    MoveKind::Ramp => "ramp",
                    MoveKind::Cut => "cut",
                    MoveKind::Link => "link",
                    MoveKind::Retract => "retract",
                },
                feed: match feed {
                    Feed::PerMinute(value) => Some(*value),
                    _ => None,
                },
                tool: &path.tool.0,
                arc,
            }
        },
    ))?;
    writer.write_all(br#","toolAxis":"#)?;
    let axis = path.start_pose().map_or([0., 0., 1.], |pose| {
        display.direction(pose.axis.get().to_array())
    });
    serde_json::to_writer(&mut *writer, &axis)?;
    writer.write_all(b"}")
}

fn display_parts(curve: &Curve3, detail: usize) -> usize {
    let (Some(radius), Some(sweep)) = (curve.radius(), curve.sweep()) else {
        return 1;
    };
    let chords = |tolerance: f64, max_angle: f64| {
        let span = 2. * (1. - (tolerance / radius).min(1.)).acos();
        (sweep / span.min(max_angle)).ceil().clamp(1., 4096.) as usize
    };
    let fine = chords(0.05, std::f64::consts::FRAC_PI_8);
    let coarse = chords(0.25, std::f64::consts::FRAC_PI_2);
    fine.min(detail.max(coarse))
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

pub(crate) fn ring_bounds(rings: &[Vec<Vec3>]) -> Option<Bounds> {
    let bounds = Aabb3::from_points(rings.iter().flatten().copied().map(Point3::from_array));
    (!bounds.is_empty()).then(|| Bounds {
        min: bounds.min.to_array(),
        max: bounds.max.to_array(),
    })
}

/// Simulation problem markers follow the selected stock and part frame.
pub(crate) fn reframe_problems(
    planned: &Planned,
    setup: &str,
    problems: &mut [Value],
) -> Result<(), String> {
    if display_setup(planned, None)?["id"] == setup {
        return Ok(());
    }
    let display = display_frame(planned, None)?;
    let selected = display_frame(planned, Some(setup))?;
    let point = |point| {
        selected
            .work(display.model(point))
            .map(|x| rounded(x, 1000.))
    };
    for problem in problems {
        if let Ok(xyz) = Vec3::deserialize(&problem["xyz"]) {
            problem["xyz"] = json!(point(xyz));
        }
        if let Ok(mut rings) = Vec::<Vec<Vec3>>::deserialize(&problem["regionRings"]) {
            for xyz in rings.iter_mut().flatten() {
                *xyz = point(*xyz);
            }
            problem["bounds"] = json!(ring_bounds(&rings));
            problem["regionRings"] = json!(rings);
        } else if let Ok(bounds) = Bounds::deserialize(&problem["bounds"]) {
            let a = point(bounds.min);
            let b = point(bounds.max);
            let min: Vec3 = std::array::from_fn(|i| a[i].min(b[i]));
            let max: Vec3 = std::array::from_fn(|i| a[i].max(b[i]));
            problem["bounds"] = json!({"min":min,"max":max});
            if problem["regionSize"].is_array() {
                let size: Vec3 = std::array::from_fn(|i| rounded(max[i] - min[i], 1000.));
                problem["regionSize"] = json!(size);
            }
        }
    }
    Ok(())
}

pub(crate) fn deviation(
    simulation: &chipwise_sim::verdict::Simulation,
    canceled: &AtomicBool,
) -> Result<Vec<u8>, String> {
    const MAX_TRIANGLES: usize = 2_000_000;
    let (positions, triangles, classes) = simulation
        .mesh_bounded_until(canceled, MAX_TRIANGLES)
        .ok_or_else(|| {
            if canceled.load(std::sync::atomic::Ordering::Relaxed) {
                "Simulation revision was superseded".into()
            } else {
                format!("Stock contour needs more than {MAX_TRIANGLES} triangles")
            }
        })?;
    let positions: Vec<_> = positions
        .into_iter()
        .map(|point| point.map(f64::from))
        .collect();
    let indices: Vec<_> = triangles.into_iter().flatten().collect();
    let colors: Vec<_> = classes
        .into_iter()
        .map(|class| match class {
            // Linear #8995a5, the workbench's plain stock colour.
            1 => [0.25, 0.30, 0.38],
            3 => [1.0, 0.13, 0.13],
            4 => [1.0, 0.63, 0.13],
            _ => [0.07, 0.73, 0.23],
        })
        .collect();
    let mut glb = Glb::default();
    glb.triangles(&positions, &indices, Some(&colors), Value::Null)?;
    glb.finish()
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

    // Both a selected blank and a fixture body are in part coordinates.
    // Their placement in the assembly is already included.
    fn body(&mut self, mesh: &BodyMesh, frame: Frame, extras: Value) -> Result<(), String> {
        let points: Vec<_> = mesh.positions.iter().map(|&p| frame.work(p)).collect();
        self.triangles(&points, mesh.triangles.as_flattened(), None, extras)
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

    /// A closed cylinder from `start` to `end`, its side in 48 facets.
    fn cylinder_mesh(
        &mut self,
        start: Vec3,
        end: Vec3,
        radius: f64,
        extras: Value,
    ) -> Result<(), String> {
        const SIDES: usize = 48;
        let axis: Vec3 = std::array::from_fn(|i| end[i] - start[i]);
        let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
        if !(length > 0. && radius > 0.) {
            return Err("fixture cylinder needs a length and a radius".into());
        }
        let w: Vec3 = axis.map(|v| v / length);
        let helper = if w[0].abs() < 0.9 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        };
        let cross = |a: Vec3, b: Vec3| -> Vec3 {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let u = {
            let c = cross(w, helper);
            let n = c.iter().map(|v| v * v).sum::<f64>().sqrt();
            c.map(|v| v / n)
        };
        let v = cross(w, u);
        let rim = |centre: Vec3, k: usize| -> Vec3 {
            let (s, c) = chipwise_trig::sin_cos(std::f64::consts::TAU * k as f64 / SIDES as f64);
            std::array::from_fn(|i| centre[i] + radius * (c * u[i] + s * v[i]))
        };
        let mut points = Vec::with_capacity(4 * SIDES + 2);
        let mut indices = Vec::with_capacity(12 * SIDES);
        // The side, its rims shared so its normals turn smoothly.
        for k in 0..SIDES {
            points.push(rim(start, k));
            points.push(rim(end, k));
        }
        for k in 0..SIDES {
            let (a, b) = (2 * k as u32, 2 * ((k + 1) % SIDES) as u32);
            indices.extend([a, b, a + 1, b, b + 1, a + 1]);
        }
        // The two flat ends, each a fan about its centre.
        for (centre, outward) in [(start, false), (end, true)] {
            let first = points.len() as u32;
            points.push(centre);
            for k in 0..SIDES {
                points.push(rim(centre, k));
            }
            for k in 0..SIDES as u32 {
                let (a, b) = (first + 1 + k, first + 1 + (k + 1) % SIDES as u32);
                indices.extend(if outward {
                    [first, a, b]
                } else {
                    [first, b, a]
                });
            }
        }
        self.triangles(&points, &indices, None, extras)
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
