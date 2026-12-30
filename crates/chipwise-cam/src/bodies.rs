//! The solids of a STEP part, and which of them a job machines, holds as
//! stock or treats as workholding. An unpicked slot is generated: the part
//! is every solid not picked for something else, the stock is the job's
//! stock setting and the fixture is the automatic vise.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Bounds, Job, Part, Stock, fixtures::Fixture, fixtures::FixtureKind};

/// Which body fills each slot, by its ID ([`Body::id`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BodySelection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture: Option<String>,
}

impl BodySelection {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn picked(&self) -> [Option<&str>; 3] {
        [&self.part, &self.stock, &self.fixture].map(Option::as_deref)
    }

    /// Whether the job machines this body: the picked part body, or else
    /// every solid of the part not picked as stock or fixture.
    pub fn machines(&self, body: &Body) -> bool {
        match &self.part {
            Some(part) => body.id == *part,
            None => body.product.is_none() && !self.picked()[1..].contains(&Some(body.id.as_str())),
        }
    }

    pub fn validate(&self, bodies: &[Body]) -> Result<(), String> {
        let used: Vec<&str> = self.picked().into_iter().flatten().collect();
        if let Some(id) = used
            .iter()
            .find(|id| !bodies.iter().any(|body| body.id == **id))
        {
            return Err(format!("The part has no body {id}"));
        }
        if (1..used.len()).any(|i| used[..i].contains(&used[i])) {
            return Err("A body can be the part, the stock or the fixture, not two of them".into());
        }
        if let Some(part) = &self.part
            && bodies
                .iter()
                .any(|body| body.id == *part && body.product.is_some())
        {
            return Err(format!(
                "Body {part} is another product of the STEP file; open the job on it"
            ));
        }
        let own = bodies.iter().filter(|body| body.product.is_none()).count();
        let picked_own = used
            .iter()
            .filter(|id| {
                bodies
                    .iter()
                    .any(|body| body.id == **id && body.product.is_none())
            })
            .count();
        if self.part.is_none() && own > 0 && picked_own >= own {
            return Err("No body is left to machine".into());
        }
        Ok(())
    }
}

/// One body: a solid of the part (its faces, in the part's face numbering)
/// or a placed instance of another product of the STEP file (no faces here,
/// its triangles are shared by product and placed in the part's frame).
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Body {
    /// `P.S` for solid S of the part's own product P; `Q` or `Q@K` for
    /// instance K of another product Q.
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub faces: Vec<usize>,
    pub bounds: Option<Bounds>,
    /// The product this body is an instance of, when it is not a solid of
    /// the part itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<usize>,
    /// Where that product's own frame sits in the part's: rows of `[R | t]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
}

/// Rows of `[R | t]`, in millimetres.
pub type Placement = [[f64; 4]; 3];

/// The part's bodies, as analysis recorded them.
pub fn bodies(part: &Part) -> Vec<Body> {
    serde_json::from_value(part.analysis["bodies"].clone()).unwrap_or_default()
}

/// The product of the STEP file the part was analysed from.
pub fn product(part: &Part) -> usize {
    part.analysis["product"].as_u64().unwrap_or(0) as usize
}

/// The product to machine when none is picked: the one with the most faces.
pub(crate) fn default_product(file: &specify_core::part::File) -> usize {
    file.parts()
        .iter()
        .enumerate()
        .max_by_key(|(index, summary)| (summary.faces, std::cmp::Reverse(*index)))
        .map_or(0, |(index, _)| index)
}

/// The file's other products, and other instances of the part's own, each
/// placed instance as a body with its bounds in the part's frame, and each
/// product's triangles in its own frame, as `{product: {positions,
/// indices}}`, for drawing, stock and workholding.
pub(crate) fn other_products(
    file: &specify_core::part::File,
    selected: usize,
    limit_mm: f64,
) -> Result<(Vec<Body>, Value), String> {
    let summaries = file.parts();
    let mut bodies = Vec::new();
    let mut meshes = serde_json::Map::new();
    for (product, summary) in summaries.iter().enumerate() {
        // The part's own product is its first instance; any others are
        // bodies like the other products'.
        let is_part = product == selected;
        if is_part && summary.instances < 2 {
            continue;
        }
        // The primary mesh is already placed. Keep shared product
        // meshes in definition coordinates, including repeated instances
        // of the selected product, and apply each document placement once.
        let other = file
            .load(Some(product))
            .map_err(|error| error.to_string())?;
        let mesh = crate::stitched_mesh(&other, limit_mm)?;
        let positions: Vec<f64> = mesh["positions"]
            .as_array()
            .map(|values| values.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default();
        let corners: Vec<[f64; 3]> = positions
            .chunks_exact(3)
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        meshes.insert(
            product.to_string(),
            json!({"positions": mesh["positions"], "indices": mesh["indices"]}),
        );
        let placements = &other.placements;
        if placements.is_empty() {
            return Err(format!("Missing STEP placement for product {product}"));
        }
        let several = placements.len() > 1;
        for (instance, placement) in placements.iter().enumerate().skip(usize::from(is_part)) {
            bodies.push(Body {
                id: if several {
                    format!("{product}@{instance}")
                } else {
                    product.to_string()
                },
                name: summary.name.clone(),
                faces: Vec::new(),
                bounds: placed_bounds(placement, &corners),
                product: Some(product),
                placement: Some(*placement),
            });
        }
    }
    Ok((bodies, Value::Object(meshes)))
}

fn place(placement: &Placement, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| (0..3).map(|j| placement[i][j] * p[j]).sum::<f64>() + placement[i][3])
}

/// The bounds of these points placed.
fn placed_bounds(placement: &Placement, points: &[[f64; 3]]) -> Option<Bounds> {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for &p in points {
        let p = place(placement, p);
        for i in 0..3 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    min[0].is_finite().then_some(Bounds { min, max })
}

/// A body's triangles in the part's frame: a solid of the part from the
/// part's mesh, another product from its own mesh, placed.
pub fn triangles(part: &Part, body: &Body) -> (Vec<[f64; 3]>, Vec<u32>) {
    let floats = |value: &Value| -> Vec<f64> {
        value
            .as_array()
            .map(|values| values.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default()
    };
    let points = |values: Vec<f64>| -> Vec<[f64; 3]> {
        values.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect()
    };
    let indices = |value: &Value| -> Vec<u32> {
        value
            .as_array()
            .map(|values| {
                values
                    .iter()
                    .filter_map(|v| Some(v.as_u64()? as u32))
                    .collect()
            })
            .unwrap_or_default()
    };
    match (body.product, body.placement) {
        (Some(product), Some(placement)) => {
            let mesh = &part.analysis["product_meshes"][product.to_string()];
            let positions = points(floats(&mesh["positions"]))
                .into_iter()
                .map(|p| place(&placement, p))
                .collect();
            (positions, indices(&mesh["indices"]))
        }
        _ => {
            let all = indices(&part.mesh["indices"]);
            let positions = points(floats(&part.mesh["positions"]));
            // Only this body's vertices, renumbered.
            let mut renumbered = std::collections::HashMap::new();
            let (mut kept, mut used) = (Vec::new(), Vec::new());
            for &face in &body.faces {
                let Some((start, count)) = part.mesh["faces"].get(face).and_then(|range| {
                    Some((range[0].as_u64()? as usize, range[1].as_u64()? as usize))
                }) else {
                    continue;
                };
                let hidden;
                let face_indices = if count == 0 {
                    hidden = indices(&part.analysis["other_face_indices"][face.to_string()]);
                    hidden.as_slice()
                } else {
                    all.get(start * 3..(start + count) * 3).unwrap_or_default()
                };
                for &index in face_indices {
                    let Some(&point) = positions.get(index as usize) else {
                        continue;
                    };
                    kept.push(*renumbered.entry(index).or_insert_with(|| {
                        used.push(point);
                        used.len() as u32 - 1
                    }));
                }
            }
            (used, kept)
        }
    }
}

/// The workbench's display extraction tolerates incomplete records. A
/// stock seed cannot silently drop a face or wrap a vertex index, even
/// when the surviving triangles happen to form a closed component.
fn check_stock_source(part: &Part, body: &Body) -> Option<()> {
    let mesh = match (body.product, body.placement) {
        (Some(product), Some(_)) => &part.analysis["product_meshes"][product.to_string()],
        (None, None) => &part.mesh,
        _ => return None,
    };
    let positions = mesh["positions"].as_array()?;
    if !positions.len().is_multiple_of(3)
        || !positions
            .iter()
            .all(|v| v.as_f64().is_some_and(f64::is_finite))
    {
        return None;
    }
    let count = positions.len() / 3;
    u32::try_from(count).ok()?;
    let indices = mesh["indices"].as_array()?;
    let valid = |values: &[Value]| {
        values.len().is_multiple_of(3)
            && values
                .iter()
                .all(|v| v.as_u64().is_some_and(|n| n < count as u64))
    };
    if !valid(indices) {
        return None;
    }
    if body.product.is_none() {
        for &face in &body.faces {
            let range = mesh["faces"].get(face)?;
            let start = usize::try_from(range[0].as_u64()?).ok()?;
            let len = usize::try_from(range[1].as_u64()?).ok()?;
            if len == 0 {
                let hidden = part.analysis["other_face_indices"]
                    .get(face.to_string())?
                    .as_array()?;
                if !valid(hidden) || hidden.is_empty() {
                    return None;
                }
            } else if start.checked_add(len)? > indices.len() / 3 {
                return None;
            }
        }
    }
    Some(())
}

/// Record the part's own solids and the file's other products as bodies
/// in a fresh analysis. In an assembly the part's solids carry its product's
/// name, as the others do.
pub(crate) fn record(
    part: &mut Part,
    product: usize,
    name: &str,
    solids: &[Vec<usize>],
    (others, meshes): (Vec<Body>, Value),
) {
    let named = |solid: usize| match (others.is_empty(), solids.len()) {
        (true, _) => String::new(),
        (false, 1) => name.to_owned(),
        (false, _) => format!("{name} {}", solid + 1),
    };
    let mut bodies: Vec<Body> = solids
        .iter()
        .enumerate()
        .map(|(solid, faces)| Body {
            id: format!("{product}.{solid}"),
            name: named(solid),
            faces: faces.clone(),
            bounds: face_bounds(part, faces),
            product: None,
            placement: None,
        })
        .collect();
    bodies.extend(others);
    part.analysis["product"] = json!(product);
    part.analysis["bodies"] = json!(bodies);
    part.analysis["product_meshes"] = meshes;
}

/// The bounds of the given faces' triangles.
fn face_bounds(part: &Part, faces: &[usize]) -> Option<Bounds> {
    let positions: Vec<f64> = part.mesh["positions"]
        .as_array()?
        .iter()
        .map(|v| v.as_f64().unwrap_or(f64::NAN))
        .collect();
    let indices = part.mesh["indices"].as_array()?;
    let ranges = part.mesh["faces"].as_array()?;
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for &face in faces {
        let Some((start, count)) = ranges
            .get(face)
            .and_then(|range| Some((range[0].as_u64()? as usize, range[1].as_u64()? as usize)))
        else {
            continue;
        };
        for index in indices.iter().skip(start * 3).take(count * 3) {
            let at = index.as_u64()? as usize * 3;
            for i in 0..3 {
                let v = *positions.get(at + i)?;
                min[i] = min[i].min(v);
                max[i] = max[i].max(v);
            }
        }
    }
    min[0].is_finite().then_some(Bounds { min, max })
}

/// The solids for the workbench: each one's index, face count and bounds.
pub fn summary(part: &Part) -> Value {
    json!(
        bodies(part)
            .iter()
            .map(|body| {
                // A product remount can only address the first occurrence.
                let can_machine = body
                    .id
                    .split_once('@')
                    .is_none_or(|(_, instance)| instance == "0");
                json!({"id":body.id, "name":body.name, "faces":body.faces.len(),
                    "bounds":body.bounds, "product":body.product, "canMachine":can_machine})
            })
            .collect::<Vec<_>>()
    )
}

/// The part restricted to the given faces: the other faces keep their
/// numbers but have no triangles, features and bounds come from the kept
/// faces only.
fn restricted(part: &Part, keep: &[usize]) -> Result<Part, String> {
    let keep: std::collections::BTreeSet<usize> = keep.iter().copied().collect();
    let mut mesh = part.mesh.clone();
    let indices = part.mesh["indices"]
        .as_array()
        .ok_or("mesh has no indices")?;
    let ranges = part.mesh["faces"]
        .as_array()
        .ok_or("mesh has no face ranges")?;
    let mut kept_indices = Vec::new();
    // The workbench restricts the target before calling the planner.
    // Keep the other solids' references to the shared vertex array out
    // of the target triangle list but available to stock and fixtures.
    let mut other_indices = serde_json::Map::new();
    let mut kept_ranges = Vec::with_capacity(ranges.len());
    for (face, range) in ranges.iter().enumerate() {
        let start = range[0].as_u64().unwrap_or(0) as usize;
        let count = range[1].as_u64().unwrap_or(0) as usize;
        let at = kept_indices.len() / 3;
        if keep.contains(&face) {
            kept_indices.extend(indices.iter().skip(start * 3).take(count * 3).cloned());
            kept_ranges.push(json!([at, count]));
        } else {
            other_indices.insert(
                face.to_string(),
                Value::Array(
                    indices
                        .iter()
                        .skip(start * 3)
                        .take(count * 3)
                        .cloned()
                        .collect(),
                ),
            );
            kept_ranges.push(json!([at, 0]));
        }
    }
    mesh["indices"] = Value::Array(kept_indices);
    mesh["faces"] = Value::Array(kept_ranges);
    let mut analysis = part.analysis.clone();
    analysis["other_face_indices"] = Value::Object(other_indices);
    if let Some(features) = analysis["features"].as_array_mut() {
        features.retain(|feature| {
            feature["faces"].as_array().is_none_or(|faces| {
                faces
                    .iter()
                    .filter_map(Value::as_u64)
                    .all(|face| keep.contains(&(face as usize)))
            })
        });
    }
    if let Some(faces) = analysis["faces"].as_array_mut() {
        faces.retain(|face| {
            face["id"]
                .as_u64()
                .is_none_or(|id| keep.contains(&(id as usize)))
        });
    }
    let mut restricted = Part {
        model: part.model.as_ref().map(|model| model.restricted(&keep)),
        sha256: part.sha256.clone(),
        bbox: part.bbox,
        analysis,
        mesh,
    };
    let keep: Vec<usize> = keep.into_iter().collect();
    restricted.bbox = face_bounds(part, &keep)
        .ok_or("The bodies to machine have no surface")?
        .validate("part")?;
    restricted.mesh["bbox"] = json!([restricted.bbox.min, restricted.bbox.max]);
    restricted.analysis["machined_faces"] = json!(keep);
    Ok(restricted)
}

/// A selected STEP solid, in part coordinates. Shared coordinates on
/// different STEP faces must be welded before checking closure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyMesh {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

impl BodyMesh {
    pub fn solid(&self) -> Result<chipwise_geom::TriMesh, String> {
        use chipwise_geom::{FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh};
        let mesh = TriMesh::new(
            self.positions.iter().copied().map(Into::into).collect(),
            self.triangles.clone(),
            vec![FaceId(0); self.triangles.len()],
            vec![FaceInfo {
                id: FaceId(0),
                hint: SurfaceHint::Freeform,
            }],
            MeshBuildOptions {
                drop_degenerate: true,
                weld_tolerance_mm: Some(1e-7),
            },
        )
        .map_err(|e| e.to_string())?;
        if !mesh.is_closed() {
            return Err("Selected body must be a closed solid".into());
        }
        Ok(mesh)
    }

    pub fn bounds(&self) -> Result<Bounds, String> {
        let bounds = self.solid()?.bounds();
        Ok(Bounds {
            min: bounds.min.to_array(),
            max: bounds.max.to_array(),
        })
    }

    pub fn part_mesh(
        &self,
        transform: impl Fn([f64; 3]) -> [f64; 3],
    ) -> Result<chipwise_stockview::BlankMesh, String> {
        // Retain the import check, but never certify stock from a welded
        // or simplified mesh. A small open seam can disappear in solid().
        self.solid()?;
        chipwise_stockview::BlankMesh::new(
            self.positions.iter().copied().map(transform).collect(),
            self.triangles.clone(),
        )
    }
}

/// Apply the job's body picks: the stock and fixture bodies become the
/// job's stock and workholding, and the part is what is left to machine.
/// `None` when the job picks no bodies and the part is used as it is.
pub fn apply(part: &Part, job: &mut Job) -> Result<Option<Part>, String> {
    let selection = job.bodies.clone();
    // A planned job can be edited and planned again, even with no picks.
    // Discard the previous role geometry before resolving the new picks.
    job.fixtures.remove_body();
    if let Stock::Mesh { authored, .. } = &job.stock {
        job.stock = authored.as_ref().clone();
    }
    if selection.is_empty() {
        return Ok(None);
    }
    let bodies = bodies(part);
    selection.validate(&bodies)?;
    let mesh = |id: &str| -> Result<BodyMesh, String> {
        let body = bodies
            .iter()
            .find(|body| body.id == id)
            .ok_or_else(|| format!("The part has no body {id}"))?;
        if selection.stock.as_deref() == Some(id) {
            check_stock_source(part, body)
                .ok_or_else(|| format!("Body {id} has invalid stock triangles"))?;
        }
        let (positions, indices) = triangles(part, body);
        let (triangles, tail) = indices.as_chunks::<3>();
        if !tail.is_empty() {
            return Err(format!("Body {id} has invalid triangles"));
        }
        let mesh = BodyMesh {
            positions,
            triangles: triangles.to_vec(),
        };
        mesh.solid()
            .map_err(|error| format!("Body {id}: {error}"))?;
        Ok(mesh)
    };
    if let Some(stock) = &selection.stock {
        job.stock = Stock::Mesh {
            mesh: mesh(stock)?,
            authored: Box::new(job.stock.clone()),
        };
    }
    if let Some(fixture) = &selection.fixture {
        let mesh = mesh(fixture)?;
        let Bounds { min, max } = mesh.bounds()?;
        job.fixtures.push(Fixture {
            min,
            max,
            label: format!("Fixture body {fixture}"),
            kind: FixtureKind::Mesh,
            mesh: Some(mesh),
        });
    }
    machined(part, &selection)
}

/// The part as the job machines it: the picked part body, or every solid of
/// the part not picked as stock or fixture. `None` when that is the whole
/// part, or the part is already restricted to it.
pub fn machined(part: &Part, selection: &BodySelection) -> Result<Option<Part>, String> {
    if selection.is_empty() {
        return Ok(None);
    }
    let bodies = bodies(part);
    selection.validate(&bodies)?;
    let mut keep: Vec<usize> = bodies
        .iter()
        .filter(|body| selection.machines(body))
        .flat_map(|body| body.faces.iter().copied())
        .collect();
    keep.sort_unstable();
    let all = bodies.iter().map(|body| body.faces.len()).sum::<usize>();
    // The whole part, or a part already restricted to these faces, is used
    // as it is.
    if keep.len() == all && part.analysis["machined_faces"].is_null()
        || part.analysis["machined_faces"] == json!(keep)
    {
        return Ok(None);
    }
    restricted(part, &keep).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Planner, Setup, analyse_step, engine::NextRegistry};

    const BODIES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/bodies.step");

    /// A STEP with a plate, a stock block and a fixture plate: picking the
    /// block as stock and the plate below as the fixture leaves the drilled
    /// plate to machine, inside that stock, held by that fixture.
    #[test]
    fn picked_stock_and_fixture_bodies_leave_the_part_to_machine() {
        let part = analyse_step(BODIES).unwrap();
        let found = bodies(&part);
        assert_eq!(found.len(), 3);
        let by_size = |x: f64, z_min: f64| {
            found
                .iter()
                .find(|body| {
                    body.bounds.is_some_and(|b| {
                        (b.max[0] - b.min[0] - x).abs() < 1e-3 && (b.min[2] - z_min).abs() < 1e-3
                    })
                })
                .unwrap()
        };
        let (plate, stock, fixture) = (by_size(40., 0.), by_size(44., -1.), by_size(60., -6.));
        assert_eq!(plate.id, "0.0");
        let job = Job {
            bodies: BodySelection {
                part: None,
                stock: Some(stock.id.clone()),
                fixture: Some(fixture.id.clone()),
            },
            setups: vec![Setup::default()],
            ..Job::default()
        };
        let planned = Planner::default()
            .outline(&part, job, &NextRegistry::default())
            .unwrap();
        assert_eq!(
            planned
                .job
                .stock
                .bounds(Bounds {
                    min: [-20., -15., 0.],
                    max: [20., 15., 10.]
                })
                .unwrap(),
            Bounds {
                min: [-22., -17., -1.],
                max: [22., 17., 11.]
            }
        );
        assert!(
            planned
                .job
                .fixtures
                .boxes()
                .iter()
                .any(|item| item.min[2] == -6. && item.max[2] == -1.)
        );
        // The fixture body holds it: no vise.
        assert!(matches!(planned.job.stock, Stock::Mesh { .. }));
        let setup = &planned.plan["setups"][0];
        assert_eq!(setup["fixtures"][0]["kind"], "mesh");
        assert!(
            setup["fixtures"][0]["mesh_model"]["triangles"]
                .as_array()
                .unwrap()
                .len()
                >= 12
        );
        assert_eq!(
            setup["workholding"],
            json!({"value": "none", "source": "body"})
        );
        assert!(
            setup["fixtures"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["kind"] != "vise"),
            "{}",
            setup["fixtures"]
        );
        // The machined part is the plate alone: its bounds and its hole.
        let machined = apply(&part, &mut planned.job.clone()).unwrap().unwrap();
        assert_eq!(machined.bbox.min, [-20., -15., 0.]);
        assert_eq!(machined.bbox.max, [20., 15., 10.]);
        assert_eq!(machined.analysis["machined_faces"], json!(plate.faces));
        let kept = plate
            .faces
            .iter()
            .copied()
            .find_map(|slot| part.face_reference(slot).map(|reference| (slot, reference)))
            .unwrap();
        assert_eq!(machined.face_slot(&kept.1), Some(kept.0));
        let removed = (0..part.mesh["faces"].as_array().unwrap().len())
            .filter(|slot| !plate.faces.contains(slot))
            .find_map(|slot| part.face_reference(slot))
            .expect("one excluded source face");
        assert!(machined.face_slot(&removed).is_none());
        // Sessions pass the restricted part into the planner.
        let mut prepared = planned.job.clone();
        assert!(apply(&machined, &mut prepared).unwrap().is_none());
        assert_eq!(prepared.stock, planned.job.stock);
        assert_eq!(
            prepared.fixtures.boxes()[0].mesh,
            planned.job.fixtures.boxes()[0].mesh
        );
        assert!(
            machined.analysis["features"]
                .as_array()
                .unwrap()
                .iter()
                .any(|feature| feature["family"] == crate::spec::targets::HOLE_FEATURE_FAMILY)
        );
        // The surface an interior chamfer is certified against is the
        // plate's alone, not the stock block or fixture around it
        // (ux40 r2 S10).
        let surface = machined.chamfer_mesh_at(f64::INFINITY).unwrap();
        for vertex in surface.vertices() {
            assert!(
                vertex.x.abs() <= 20. + 1e-6
                    && vertex.y.abs() <= 15. + 1e-6
                    && (-1e-6..=10. + 1e-6).contains(&vertex.z),
                "{vertex:?}"
            );
        }
        // The same body cannot fill two slots.
        let mut twice = Job {
            bodies: BodySelection {
                part: Some(plate.id.clone()),
                stock: Some(plate.id.clone()),
                fixture: None,
            },
            ..Job::default()
        };
        assert!(apply(&part, &mut twice).is_err());
    }

    /// A part written as build123d writes it, an assembly product holding
    /// the part's own product, each with its own unit context, is read as
    /// that one part.
    #[test]
    fn a_one_part_assembly_is_read_as_its_part() {
        const ASSEMBLY: &[u8] =
            include_bytes!("../../../cam/fixtures/coupons/one-part-assembly.step");
        let part = analyse_step(ASSEMBLY).unwrap();
        assert_eq!(part.bbox.min, [-20., -15., 0.]);
        assert_eq!(part.bbox.max, [20., 15., 10.]);
        assert_eq!(bodies(&part).len(), 1);
    }

    const NESTED: &str = include_str!("../../../cam/fixtures/coupons/one-part-assembly.step");

    #[test]
    fn mesh_precision_preserves_placed_product_faces_and_body_identity() {
        let bytes = NESTED.replace(
            "#34 = CARTESIAN_POINT('',(0.,0.,0.))",
            "#34 = CARTESIAN_POINT('',(4.,5.,6.))",
        );
        let original = analyse_step(bytes.as_bytes()).unwrap();
        let product = product(&original);
        let fine =
            crate::analyse_step_product_with_mesh_limit(bytes.as_bytes(), Some(product), 0.002)
                .unwrap();
        assert_eq!(original.step_frame(), Some(crate::StepFrame::Document));
        assert_eq!(original.step_frame(), fine.step_frame());
        assert_eq!(original.bbox, fine.bbox);
        assert_eq!(original.sha256, fine.sha256);
        assert_ne!(original.geometry_key(), fine.geometry_key());
        assert_eq!(original.mesh_limit_mm(), None);
        assert_eq!(fine.mesh_limit_mm(), Some(0.002));
        let body_ids = |part: &Part| {
            bodies(part)
                .into_iter()
                .map(|body| body.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(body_ids(&original), body_ids(&fine));
        for slot in 0..original.mesh["faces"].as_array().unwrap().len() {
            if let Some(pick) = original.face_reference(slot) {
                assert_eq!(fine.face_slot(&pick), Some(slot));
            }
        }
        for slot in 0..original.mesh["edges"].as_array().unwrap().len() {
            if let Some(pick) = original.edge_reference(slot) {
                assert_eq!(fine.edge_slot(&pick), Some(slot));
            }
        }
        let mut job = Job::default();
        job.step.product = Some(product);
        job.step.mesh_limit_mm = Some(0.002);
        job.step.frame = fine.step_frame();
        job.check_step_frame(&fine).unwrap();
        assert!(
            job.check_step_frame(&original)
                .unwrap_err()
                .contains("mesh deflection limit")
        );

        let cached = Part::from_cached_import_with_mesh_limit(
            std::sync::Arc::new(bytes.into_bytes()),
            fine.sha256.clone(),
            fine.bbox,
            fine.analysis.clone(),
            fine.mesh.clone(),
            fine.mesh_limit_mm(),
        )
        .unwrap();
        assert_eq!(fine.geometry_key(), cached.geometry_key());
        job.check_step_frame(&cached).unwrap();
    }

    #[test]
    fn nested_document_placement_survives_picking_meshing_cache_and_reopening() {
        // The two levels place a 40 x 30 x 10 plate in centimetres.
        // Parent rotates +90 degrees around X, child translates (4,5,6).
        let bytes = NESTED
            .replace(
                "#16 = CARTESIAN_POINT('',(0.,0.,0.))",
                "#16 = CARTESIAN_POINT('',(1.,2.,3.))",
            )
            .replace(
                "#17 = DIRECTION('',(0.,0.,1.))",
                "#17 = DIRECTION('',(0.,-1.,0.))",
            )
            .replace(
                "#34 = CARTESIAN_POINT('',(0.,0.,0.))",
                "#34 = CARTESIAN_POINT('',(4.,5.,6.))",
            )
            .replace(".MILLI.,.METRE.", ".CENTI.,.METRE.")
            .into_bytes();
        let part = analyse_step(&bytes).unwrap();
        let expected = Bounds {
            min: [-150., -140., -70.],
            max: [250., -40., 230.],
        };
        assert_eq!(part.bbox, expected);
        let top = part
            .model
            .as_ref()
            .unwrap()
            .faces()
            .find(|face| face.direction == Some([0., -1., 0.]) && face.centroid[1] == -140.)
            .unwrap()
            .id;
        let edge = part
            .model
            .as_ref()
            .unwrap()
            .polylines()
            .position(|line| {
                line.is_some_and(|line| line.iter().all(|p| p[1] == -140. && p[0] == -150.))
            })
            .unwrap();
        let restored = Part::from_cached_import(
            std::sync::Arc::new(bytes),
            part.sha256.clone(),
            part.bbox,
            part.analysis.clone(),
            part.mesh.clone(),
        )
        .unwrap();
        assert_eq!(
            restored.face_slot(&part.face_reference(top).unwrap()),
            Some(top)
        );
        assert_eq!(
            restored.edge_slot(&part.edge_reference(edge).unwrap()),
            Some(edge)
        );
        let lazy = restored.step_source().unwrap();
        assert_eq!(lazy.geometry().unwrap().bounds().min, expected.min);
        for mesh in [
            &*restored.chamfer_mesh_at(f64::INFINITY).unwrap(),
            &crate::engine::environment::part_mesh(&restored).unwrap(),
        ] {
            assert!(mesh.vertices().iter().any(|p| p.to_array() == expected.min));
            assert!(mesh.vertices().iter().any(|p| p.to_array() == expected.max));
        }
        let mut job = Job {
            setups: vec![Setup::default()],
            ..Job::default()
        };
        job.step.sha256 = part.sha256.clone();
        assert!(
            job.check_step_frame(&part)
                .unwrap_err()
                .contains("placement")
        );
        job.step.frame = part.step_frame();
        assert_eq!(json!(job.step)["frame"], "document");
        job.check_step_frame(&restored).unwrap();
    }

    #[test]
    fn oblique_first_instance_does_not_move_other_occurrences_on_product_change() {
        let bytes = include_str!("../../../cam/fixtures/coupons/instances-assembly.step")
            .replace(
                "#16 = CARTESIAN_POINT('',(0.,0.,0.))",
                "#16 = CARTESIAN_POINT('',(10.,20.,30.))",
            )
            .replace(
                "#17 = DIRECTION('',(0.,0.,1.))",
                "#17 = DIRECTION('',(12.,16.,15.))",
            )
            .replace(
                "#18 = DIRECTION('',(1.,0.,-0.))",
                "#18 = DIRECTION('',(4.,-3.,0.))",
            );
        let plate = analyse_step(bytes.as_bytes()).unwrap();
        // R columns (4,-3,0)/5, (9,12,-20)/25, (12,16,15)/25.
        let check_bounds = |bounds: Bounds| {
            for i in 0..3 {
                assert!(
                    (bounds.min[i] - [-11.4, 0.8, 18.][i]).abs() < 1e-6,
                    "{bounds:?}"
                );
                assert!(
                    (bounds.max[i] - [36.2, 45.6, 48.][i]).abs() < 1e-6,
                    "{bounds:?}"
                );
            }
        };
        check_bounds(plate.bbox);
        assert!(
            plate
                .model
                .as_ref()
                .unwrap()
                .faces()
                .any(|face| face.kind == "plane" && face.direction == Some([0.48, 0.64, 0.6]))
        );
        let found = bodies(&plate);
        let twin = found.iter().find(|b| b.id.ends_with("@1")).unwrap();
        assert_eq!(twin.bounds.unwrap().min, [30., -15., 0.]);
        assert_eq!(
            triangles(&plate, twin)
                .0
                .iter()
                .map(|p| p[0])
                .fold(f64::NEG_INFINITY, f64::max),
            70.
        );
        let other = found
            .iter()
            .find(|b| b.product.is_some_and(|p| p != product(&plate)))
            .unwrap();
        let remounted = crate::analyse_step_product(bytes.as_bytes(), other.product).unwrap();
        assert_eq!(remounted.bbox, other.bounds.unwrap());
        let found = bodies(&remounted);
        check_bounds(
            found
                .iter()
                .find(|b| b.id.ends_with("@0"))
                .unwrap()
                .bounds
                .unwrap(),
        );
        assert_eq!(
            found.iter().find(|b| b.id == twin.id).unwrap().bounds,
            twin.bounds
        );
        for item in summary(&remounted).as_array().unwrap() {
            assert_eq!(item["canMachine"], item["id"] != twin.id);
        }
    }

    #[test]
    fn unresolved_or_ambiguous_occurrences_do_not_become_identity() {
        for invalid in [
            NESTED.replace("#42 = CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#43,#45);", ""),
            NESTED.replace(
                "#17 = DIRECTION('',(0.,0.,1.))",
                "#17 = DIRECTION('',(1.,0.,0.))",
            ),
            NESTED.replace(
                "#42 = ",
                "#900 = CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#43,#45);\n#42 = ",
            ),
            NESTED.replace("RELATIONSHIP('','',#32,#10)", "RELATIONSHIP('','',#55,#10)"),
        ] {
            let error = analyse_step(invalid.as_bytes())
                .err()
                .expect("refuse bad placement");
            assert!(error.contains("placement"), "{error}");
        }
    }

    /// A product placed twice: the part is its first instance, and the
    /// second is a body drawn where it sits, as another product's are.
    #[test]
    fn another_instance_of_the_part_is_a_body() {
        const ASSEMBLY: &[u8] =
            include_bytes!("../../../cam/fixtures/coupons/instances-assembly.step");
        let part = analyse_step(ASSEMBLY).unwrap();
        assert_eq!(part.bbox.min, [-20., -15., 0.]);
        assert_eq!(part.bbox.max, [20., 15., 10.]);
        let found = bodies(&part);
        assert_eq!(found.len(), 3, "{found:?}");
        let twin = found
            .iter()
            .find(|body| body.product == Some(product(&part)))
            .unwrap();
        assert!(twin.id.ends_with("@1"), "{twin:?}");
        let bounds = twin.bounds.unwrap();
        assert_eq!(bounds.min, [30., -15., 0.]);
        assert_eq!(bounds.max, [70., 15., 10.]);
        let (points, _) = triangles(&part, twin);
        assert!(points.iter().all(|p| (30. ..=70.).contains(&p[0])));
        assert!(!BodySelection::default().machines(twin));
    }

    /// The bodies coupon written as an assembly, one product per solid and
    /// a unit context for each, as OpenCascade (and CAD exports) write it:
    /// the plate, with the most faces, is the part; the other products are
    /// bodies placed in its frame that can be the stock and fixture, and
    /// either can be read as the part instead.
    #[test]
    fn an_assembly_lists_its_other_products_as_bodies() {
        const ASSEMBLY: &[u8] =
            include_bytes!("../../../cam/fixtures/coupons/bodies-assembly.step");
        let part = analyse_step(ASSEMBLY).unwrap();
        assert_eq!(part.bbox.min, [-20., -15., 0.]);
        assert_eq!(part.bbox.max, [20., 15., 10.]);
        let found = bodies(&part);
        assert_eq!(found.len(), 3, "{found:?}");
        let other = |z_min: f64| {
            found
                .iter()
                .find(|body| body.bounds.is_some_and(|b| (b.min[2] - z_min).abs() < 1e-6))
                .unwrap()
        };
        let (stock, fixture) = (other(-1.), other(-6.));
        assert!(stock.product.is_some() && stock.faces.is_empty());
        // Each is drawn as its own triangles, placed where it sits.
        for body in [stock, fixture] {
            let (points, indices) = triangles(&part, body);
            assert!(indices.len() >= 36, "{body:?}");
            let bounds = body.bounds.unwrap();
            for i in 0..3 {
                let along = points.iter().map(|p| p[i]);
                assert!((along.clone().fold(f64::INFINITY, f64::min) - bounds.min[i]).abs() < 1e-9);
                assert!((along.fold(f64::NEG_INFINITY, f64::max) - bounds.max[i]).abs() < 1e-9);
            }
        }
        let mut job = Job {
            bodies: BodySelection {
                part: None,
                stock: Some(stock.id.clone()),
                fixture: Some(fixture.id.clone()),
            },
            ..Job::default()
        };
        // The part's own solid stays whole; the block is the stock.
        assert!(apply(&part, &mut job).unwrap().is_none());
        assert_eq!(
            job.stock
                .bounds(Bounds {
                    min: [-20., -15., 0.],
                    max: [20., 15., 10.]
                })
                .unwrap(),
            Bounds {
                min: [-22., -17., -1.],
                max: [22., 17., 11.]
            }
        );
        // A replan never accumulates generated fixtures or wraps the
        // mesh again. Clear each role, including the final pick, after
        // saving the resolved job and reading it back.
        apply(&part, &mut job).unwrap();
        let mut restored: Job = serde_json::from_slice(&serde_json::to_vec(&job).unwrap()).unwrap();
        assert_eq!(restored.fixtures.boxes().len(), 1);
        restored.bodies.stock = None;
        apply(&part, &mut restored).unwrap();
        assert_eq!(restored.stock, Stock::default());
        assert_eq!(restored.fixtures.boxes().len(), 1);
        restored.bodies.fixture = None;
        assert!(apply(&part, &mut restored).unwrap().is_none());
        assert!(restored.fixtures.boxes().is_empty());
        // Another product cannot be the part without reading it.
        job.bodies = BodySelection {
            part: Some(stock.id.clone()),
            ..Default::default()
        };
        assert!(
            apply(&part, &mut job)
                .err()
                .unwrap()
                .contains("another product")
        );
        let block = crate::analyse_step_product(ASSEMBLY, stock.product).unwrap();
        assert_eq!(block.bbox.min, [-22., -17., -1.]);
        assert_eq!(bodies(&block).len(), 3);
        // The drilled plate now comes from a different product. The
        // tessellation on both sides of its bore edges must still agree.
        let plate = bodies(&block)
            .into_iter()
            .find(|body| body.product == Some(product(&part)))
            .unwrap();
        let mut job = Job::default();
        job.bodies.fixture = Some(plate.id);
        apply(&block, &mut job).unwrap();
        assert!(job.fixtures.boxes()[0].mesh.is_some());
    }

    #[test]
    fn lossy_display_extraction_cannot_authorize_a_stock_body() {
        let part = analyse_step(BODIES).unwrap();
        let stock = bodies(&part)
            .into_iter()
            .find(|b| b.bounds.is_some_and(|b| b.min[2] == -1.))
            .unwrap();
        let mut job = Job::default();
        job.bodies.stock = Some(stock.id.clone());
        let restricted = apply(&part, &mut job).unwrap().unwrap();
        let face = stock.faces[0];
        let at = 3 * part.mesh["faces"][face][0].as_u64().unwrap() as usize;
        let extra = 1_u64 << 32;
        let copy = |p: &Part| Part {
            model: None,
            sha256: p.sha256.clone(),
            bbox: p.bbox,
            mesh: p.mesh.clone(),
            analysis: p.analysis.clone(),
        };
        let mut wrapped = copy(&part);
        wrapped.mesh["indices"][at] = json!(part.mesh["indices"][at].as_u64().unwrap() + extra);
        assert_eq!(triangles(&wrapped, &stock), triangles(&part, &stock));
        let mut hidden = copy(&restricted);
        let index = &mut hidden.analysis["other_face_indices"][face.to_string()][0];
        *index = json!(index.as_u64().unwrap() + extra);
        assert_eq!(triangles(&hidden, &stock), triangles(&restricted, &stock));
        let mut bad_range = copy(&part);
        bad_range.mesh["faces"][face][0] = json!(u64::MAX);
        let mut dropped = copy(&part);
        dropped.mesh["positions"]
            .as_array_mut()
            .unwrap()
            .push(Value::Null);
        assert_eq!(triangles(&dropped, &stock), triangles(&part, &stock));
        for corrupt in [wrapped, hidden, bad_range, dropped] {
            assert!(
                apply(&corrupt, &mut job.clone())
                    .err()
                    .unwrap()
                    .contains("invalid stock triangles")
            );
        }
    }

    #[test]
    fn body_stock_keeps_a_sub_weld_seam_out_of_continuous_evidence() {
        for gap in [0., 1e-8] {
            let mesh = BodyMesh {
                positions: vec![
                    [0.; 3],
                    [4., 0., 0.],
                    [0., 4., 0.],
                    [0., 0., 4.],
                    [gap, 0., 0.],
                ],
                triangles: vec![[4, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
            };
            assert!(mesh.solid().unwrap().is_closed());
            let blank = mesh.part_mesh(|p| p).unwrap();
            let mut stock = crate::engine::stock::JobStock::new(mesh.bounds().unwrap(), 0.1);
            stock.seed_body(&blank, 0.1).unwrap();
            let snapshot = stock.query_view().unwrap();
            assert_eq!(snapshot.continuous_stock().is_some(), gap == 0.);
        }
    }

    /// The sloping face of x+y+z=4 leaves most of its bounding box empty.
    #[test]
    fn body_mesh_keeps_the_empty_corner_in_planning_and_fixture_clearance() {
        use chipwise_geom::Point3;
        let mesh = BodyMesh {
            positions: vec![[0.; 3], [4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        };
        let blank = mesh.part_mesh(|p| p).unwrap();
        let mut stock = crate::engine::stock::JobStock::new(mesh.bounds().unwrap(), 0.1);
        stock.seed_body(&blank, 0.1).unwrap();
        let snapshot = stock.query_view().unwrap();
        assert!(snapshot.occupied(Point3::splat(0.5)).unwrap().inside);
        assert!(!snapshot.occupied(Point3::splat(2.)).unwrap().inside);

        let setup = json!({
            "origin_model":[1.,2.,3.],"rotation":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
            "fixtures":[{"id":"wedge","kind":"mesh","appliesTo":"all","min":[-1.,-2.,-3.],"max":[3.,2.,1.],"mesh_model":mesh}]
        });
        let fixtures = crate::engine::environment::fixture_meshes(&setup, &["op"]).unwrap();
        assert_eq!(fixtures[0].mesh.triangles().len(), 4);
        assert_eq!(fixtures[0].mesh.bounds().min, Point3::ZERO);
        // A box in the empty corner overlaps all three axes, but clears
        // the actual sloping face. Moving the same box inward interferes.
        let blockers = |low: f64| {
            let geometry = json!({"setups":[{
                "id":"s","origin_model":[0.,0.,0.],"rotation":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]],
                "stock":{"min":[0.,0.,0.],"max":[4.,4.,4.]},
                "fixtures":[{"source":"job","kind":"box","min":[low,low,low],"max":[3.,3.,3.]}]
            }]});
            crate::fixtures::plan_blockers(
                &geometry,
                &Stock::Mesh {
                    mesh: mesh.clone(),
                    authored: Box::default(),
                },
                None,
            )
        };
        assert!(blockers(2.).is_empty());
        assert_eq!(blockers(0.5).len(), 1);
        let mut open = mesh;
        open.triangles.pop();
        assert!(open.solid().is_err());
    }
}
