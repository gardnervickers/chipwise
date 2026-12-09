//! The solids of a STEP part, and which of them a job machines, holds as
//! stock or treats as workholding. An unpicked slot is generated: the part
//! is every solid not picked for something else, the stock is the job's
//! stock setting and the fixture is the automatic vise.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Bounds, Job, Part, Stock, fixtures::Fixture, fixtures::FixtureKind};

/// Which solid fills each slot, by its index in the part's solids.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BodySelection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture: Option<usize>,
}

impl BodySelection {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn validate(&self, count: usize) -> Result<(), String> {
        let picked = [self.part, self.stock, self.fixture];
        if let Some(body) = picked.iter().flatten().find(|body| **body >= count) {
            return Err(format!("The part has no body {body}"));
        }
        let used: Vec<_> = picked.iter().flatten().collect();
        if (1..used.len()).any(|i| used[..i].contains(&used[i])) {
            return Err("A body can be the part, the stock or the fixture, not two of them".into());
        }
        if self.part.is_none() && used.len() >= count && count > 0 {
            return Err("No body is left to machine".into());
        }
        Ok(())
    }
}

/// One solid of the part: its faces, in the part's face numbering, and the
/// bounds of its tessellation.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Body {
    pub faces: Vec<usize>,
    pub bounds: Option<Bounds>,
}

/// The part's solids, as analysis recorded them.
pub fn bodies(part: &Part) -> Vec<Body> {
    serde_json::from_value(part.analysis["bodies"].clone()).unwrap_or_default()
}

/// Record each solid's faces and bounds in a fresh analysis.
pub(crate) fn record(part: &mut Part, solids: &[Vec<usize>]) {
    let bodies: Vec<Body> = solids
        .iter()
        .map(|faces| Body {
            faces: faces.clone(),
            bounds: face_bounds(part, faces),
        })
        .collect();
    part.analysis["bodies"] = json!(bodies);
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
            .enumerate()
            .map(|(index, body)| json!({"id":index, "faces":body.faces.len(),
                "bounds":body.bounds}))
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
    let mut kept_ranges = Vec::with_capacity(ranges.len());
    for (face, range) in ranges.iter().enumerate() {
        let start = range[0].as_u64().unwrap_or(0) as usize;
        let count = range[1].as_u64().unwrap_or(0) as usize;
        let at = kept_indices.len() / 3;
        if keep.contains(&face) {
            kept_indices.extend(indices.iter().skip(start * 3).take(count * 3).cloned());
            kept_ranges.push(json!([at, count]));
        } else {
            kept_ranges.push(json!([at, 0]));
        }
    }
    mesh["indices"] = Value::Array(kept_indices);
    mesh["faces"] = Value::Array(kept_ranges);
    let mut analysis = part.analysis.clone();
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
        chamfer_surface: part
            .chamfer_surface
            .as_ref()
            .map(|surface| surface.reopened()),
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

/// Apply the job's body picks: the stock and fixture bodies become the
/// job's stock and workholding, and the part is what is left to machine.
/// `None` when the job picks no bodies and the part is used as it is.
pub fn apply(part: &Part, job: &mut Job) -> Result<Option<Part>, String> {
    let selection = job.bodies;
    if selection.is_empty() {
        return Ok(None);
    }
    let bodies = bodies(part);
    selection.validate(bodies.len())?;
    if let Some(stock) = selection.stock {
        let Bounds { min, max } = bodies[stock]
            .bounds
            .ok_or_else(|| format!("Body {stock} has no surface"))?;
        job.stock = Stock::Bounds { min, max };
    }
    if let Some(fixture) = selection.fixture {
        let Bounds { min, max } = bodies[fixture]
            .bounds
            .ok_or_else(|| format!("Body {fixture} has no surface"))?;
        let label = format!("Fixture body {fixture}");
        // A job planned again already holds it.
        if !job.fixtures.boxes().iter().any(|item| item.label == label) {
            job.fixtures.push(Fixture {
                min,
                max,
                label,
                kind: FixtureKind::Box,
            });
        }
    }
    machined(part, selection)
}

/// The part as the job machines it: the picked part body, or every body
/// not picked as stock or fixture. `None` when that is the whole part, or
/// the part is already restricted to it.
pub fn machined(part: &Part, selection: BodySelection) -> Result<Option<Part>, String> {
    if selection.is_empty() {
        return Ok(None);
    }
    let bodies = bodies(part);
    selection.validate(bodies.len())?;
    let mut keep: Vec<usize> = match selection.part {
        Some(body) => bodies[body].faces.clone(),
        None => bodies
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                Some(*index) != selection.stock && Some(*index) != selection.fixture
            })
            .flat_map(|(_, body)| body.faces.iter().copied())
            .collect(),
    };
    keep.sort_unstable();
    // A part already restricted to these faces is used as it is.
    if part.analysis["machined_faces"] == json!(keep) {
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
                .position(|body| {
                    body.bounds.is_some_and(|b| {
                        (b.max[0] - b.min[0] - x).abs() < 1e-3 && (b.min[2] - z_min).abs() < 1e-3
                    })
                })
                .unwrap()
        };
        let (plate, stock, fixture) = (by_size(40., 0.), by_size(44., -1.), by_size(60., -6.));
        let job = Job {
            bodies: BodySelection {
                part: None,
                stock: Some(stock),
                fixture: Some(fixture),
            },
            setups: vec![Setup::default()],
            ..Job::default()
        };
        let planned = Planner::default()
            .outline(&part, job, &NextRegistry::default())
            .unwrap();
        assert_eq!(
            planned.job.stock,
            Stock::Bounds {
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
        let setup = &planned.plan["setups"][0];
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
        assert_eq!(
            machined.analysis["machined_faces"],
            json!(found[plate].faces)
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
        let surface = machined
            .chamfer_surface
            .as_ref()
            .unwrap()
            .mesh(&machined)
            .unwrap();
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
                part: Some(plate),
                stock: Some(plate),
                fixture: None,
            },
            ..Job::default()
        };
        assert!(apply(&part, &mut twice).is_err());
    }
}
