use super::CutterDescriptors;
use super::force::{Definition, ForceModels, Query};
use crate::{Bounds, EngagementModel, Move, Settings, geometry::GeometryCatalog};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Deserialize)]
struct Coordinates {
    x: f64,
    y: f64,
    z: f64,
}

impl Coordinates {
    fn xyz(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
}

#[derive(Deserialize)]
struct StockBox {
    min: Coordinates,
    max: Coordinates,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StockInput {
    Box(StockBox),
    Boxes(Vec<StockBox>),
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum MoveKind {
    #[serde(
        alias = "feed",
        alias = "lead",
        alias = "plunge",
        alias = "retract",
        alias = "link"
    )]
    Cut,
    Rapid,
}

#[derive(Deserialize)]
struct Chord {
    from: [f64; 3],
    to: [f64; 3],
    dir: i8,
    tool: Option<Value>,
    kind: MoveKind,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsInput {
    angular_step_deg: Option<f64>,
    profile_bands: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[serde(rename = "forceModels")]
    force_models: Option<HashMap<String, Definition>>,
    stock: Option<StockInput>,
    moves: Option<Vec<Chord>>,
    settings: Option<SettingsInput>,
    samples: Option<Vec<Sample>>,
}

#[derive(Deserialize)]
struct Sample {
    index: usize,
    fraction: f64,
    #[serde(default)]
    detail: bool,
    force: Option<Query>,
}

struct Program {
    geometry: EngagementModel,
    forces: ForceModels,
    tool_ids: Vec<Option<usize>>,
}

impl Program {
    fn evaluate(&self, samples: Vec<Sample>) -> Result<Value, String> {
        let mut work = 0;
        let mut results = Vec::with_capacity(samples.len());
        for sample in samples {
            let contact = if sample.detail {
                self.geometry
                    .sample_detailed(sample.index, sample.fraction)?
            } else {
                self.geometry.sample(sample.index, sample.fraction)?
            };
            let mut value = serde_json::to_value(&contact).map_err(|e| e.to_string())?;
            if let Some(force) = sample.force {
                if contact.status != crate::Status::Ok {
                    return Err("unknown engagement cannot be evaluated as a cutting force".into());
                }
                let loads = self.forces.sample(
                    &self.geometry,
                    sample.index,
                    sample.fraction,
                    self.tool_ids[sample.index],
                    force,
                    &mut work,
                )?;
                value["force"] = serde_json::to_value(loads).map_err(|e| e.to_string())?;
            }
            results.push(value);
        }
        Ok(Value::Object(serde_json::Map::from_iter([(
            "results".into(),
            Value::Array(results),
        )])))
    }
}

/// Stateful JSON-lines interpreter. Supply a registry when embedding custom cutter
/// providers. A successful registration replaces the previous program atomically.
pub struct JsonSession {
    descriptors: CutterDescriptors,
    model: Option<Program>,
}

impl JsonSession {
    pub fn new(descriptors: CutterDescriptors) -> Self {
        Self {
            descriptors,
            model: None,
        }
    }

    pub fn handle(&mut self, line: &str) -> Result<Value, String> {
        self.handle_request(serde_json::from_str(line).map_err(|e| e.to_string())?)
    }

    /// Use an already parsed request when embedding the simulator in a server.
    pub fn handle_value(&mut self, value: Value) -> Result<Value, String> {
        self.handle_request(serde_json::from_value(value).map_err(|e| e.to_string())?)
    }

    fn handle_request(&mut self, request: Request) -> Result<Value, String> {
        if request.stock.is_some() || request.moves.is_some() {
            let boxes = match request.stock.ok_or("A program requires stock")? {
                StockInput::Box(b) => vec![b],
                StockInput::Boxes(boxes) => boxes,
            };
            let boxes = boxes
                .into_iter()
                .map(|b| Bounds {
                    min: b.min.xyz(),
                    max: b.max.xyz(),
                })
                .collect();
            let chords = request.moves.ok_or("A program requires moves")?;
            let mut catalog = GeometryCatalog::default();
            // A timeline repeats the same descriptor across thousands of chords.
            // Intern providers within this program; their handles belong to its catalog.
            let mut tools = HashMap::new();
            let mut moves = Vec::with_capacity(chords.len());
            let mut tool_ids = Vec::with_capacity(chords.len());
            for (index, m) in chords.into_iter().enumerate() {
                let resolved = match m.tool {
                    Some(descriptor) => {
                        if let Some(&entry) = tools.get(&descriptor) {
                            Some(entry)
                        } else {
                            let tool = self
                                .descriptors
                                .resolve(&descriptor, &mut catalog)
                                .map_err(|error| format!("move {index}: {error}"))?;
                            let entry = (tools.len(), tool);
                            tools.insert(descriptor, entry);
                            Some(entry)
                        }
                    }
                    None => None,
                };
                tool_ids.push(resolved.map(|(id, _)| id));
                moves.push(Move {
                    from: m.from,
                    to: m.to,
                    dir: m.dir,
                    tool: resolved.map(|(_, tool)| tool),
                    rapid: matches!(m.kind, MoveKind::Rapid),
                });
            }
            let mut settings = Settings::default();
            let input = request.settings.unwrap_or_default();
            if let Some(step) = input.angular_step_deg {
                settings.angular_step_deg = step;
            }
            if let Some(bands) = input.profile_bands {
                settings.profile_bands = bands;
            }
            let next = Program {
                geometry: EngagementModel::with_geometries(boxes, moves, settings, catalog)?,
                forces: ForceModels::new(request.force_models.unwrap_or_default(), &tools)?,
                tool_ids,
            };
            let result = match request.samples {
                Some(samples) => next.evaluate(samples)?,
                None => json!({ "ready": true }),
            };
            self.model = Some(next);
            Ok(result)
        } else {
            if request.settings.is_some() || request.force_models.is_some() {
                return Err("Settings and forceModels must accompany the program".into());
            }
            let current = self
                .model
                .as_ref()
                .ok_or("Supply stock and moves before requesting samples")?;
            current.evaluate(request.samples.ok_or("Expected a samples array")?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_edge_forces_scale_with_modal_feed_and_match_only_the_paired_cutter() {
        let cutter = json!({"shape":"flat","radius":3.0,"fluteLength":8});
        // One cylindrical flute at one axial quadrature station. Full slot in
        // +X: at phase zero the chip is thickest and a clockwise spindle
        // receives a +Y reaction and positive torque about its axis.
        let definition = json!({
            "tool":cutter, "rotation":"clockwise",
            "coefficients":{"shearNPerMm2":[1000,0,0], "edgeNPerMm":[10,0,0]},
            "teeth":[{"phaseOffsetRad":0, "stations":[{"radiusMm":3,"heightMm":1,
                "phaseOffsetRad":0,"normal":[1,0],"widthMm":2,"edgeLengthMm":2}]}]
        });
        let mut other = cutter.clone();
        // Same rotating envelope, different physical tooth descriptor.
        other["id"] = json!("other");
        let cut = |tool: &Value| json!({"from":[-15,0,-2],"to":[15,0,-2],"kind":"cut","dir":1,"tool":tool});
        let mut session = JsonSession::new(CutterDescriptors::default());
        let program = json!({"stock":{"min":{"x":-10,"y":-4,"z":-3},"max":{"x":10,"y":4,"z":0}},
            "moves":[cut(&cutter),cut(&other)], "forceModels":{"mill":definition}});
        assert_eq!(
            session.handle(&program.to_string()).unwrap(),
            json!({"ready":true})
        );
        let sample = json!({"index":0,"fraction":0.5,"force":{"model":"mill","feedMmMin":600,"rpm":5000,"phases":4}});
        let mut slower = sample.clone();
        slower["force"]["feedMmMin"] = json!(300);
        let result = session
            .handle(&json!({"samples":[sample,slower,{"index":0,"fraction":0.5}]}).to_string())
            .unwrap();
        let f = &result["results"][0]["force"];
        assert_eq!(f["peak"]["forceWorldN"], json!([0., 260., 0.]));
        assert!((f["peak"]["torqueNm"].as_f64().unwrap() - 0.78).abs() < 1e-10);
        assert_eq!(f["mean"]["forceWorldN"], json!([0., 65., 0.]));
        assert_eq!(result["results"][1]["force"]["peakNormN"], 140.);
        assert!(result["results"][2].get("force").is_none());

        let mut wrong = sample.clone();
        wrong["index"] = json!(1);
        assert!(
            session
                .handle(&json!({"samples":[wrong]}).to_string())
                .unwrap_err()
                .contains("different cutter")
        );
        let mut invalid = program;
        invalid["forceModels"]["mill"]["teeth"][0]["stations"][0]["normal"] = json!([0, 0]);
        assert!(session.handle(&invalid.to_string()).is_err());
        assert!(
            session
                .handle(&json!({"samples":[sample]}).to_string())
                .is_ok()
        );
    }
}
