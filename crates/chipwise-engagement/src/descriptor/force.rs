//! Bind reusable physical edge models to the exact cutter descriptors in one program.
use crate::edge_force::{
    EdgeForceModel, EdgeStation, ForceCoefficients, RevolutionLoads, Rotation, Tooth,
};
use crate::{EngagementModel, Shape, Tool};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::f64::consts::TAU;

const MAX_WORK: usize = 32_000_000; // station × phase evaluations per request
const MAX_PHASES: usize = 65_536;
const MAX_STATIONS: usize = 65_536; // across all registered models

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Station {
    radius_mm: f64,
    height_mm: f64,
    phase_offset_rad: f64,
    normal: [f64; 2],
    width_mm: f64,
    edge_length_mm: f64,
    passage_fraction: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Edge {
    phase_offset_rad: f64,
    stations: Vec<Station>,
}

/// Equal passage timing follows from equal tooth pitch only if the same local
/// edge visits this meridian on every tooth with the same phase offset.
fn uniform_passages(teeth: &[Edge]) -> bool {
    let pitch = TAU / teeth.len() as f64;
    let mut angles: Vec<_> = teeth
        .iter()
        .map(|t| t.phase_offset_rad.rem_euclid(TAU))
        .collect();
    angles.sort_by(f64::total_cmp);
    teeth.iter().all(|t| t.stations == teeth[0].stations)
        && angles.iter().enumerate().all(|(i, a)| {
            let next = if i + 1 == angles.len() {
                angles[0] + TAU
            } else {
                angles[i + 1]
            };
            (next - a - pitch).abs() <= 1e-8
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Definition {
    tool: Value,
    teeth: Vec<Edge>,
    rotation: Rotation,
    coefficients: ForceCoefficients,
}

struct Binding {
    tool_id: usize,
    model: EdgeForceModel,
    stations: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Query {
    model: String,
    feed_mm_min: f64,
    rpm: f64,
    phases: usize,
}

pub(super) struct ForceModels {
    bindings: HashMap<String, Binding>,
}

impl ForceModels {
    pub(super) fn new(
        definitions: HashMap<String, Definition>,
        tools: &HashMap<Value, (usize, Tool)>,
    ) -> Result<Self, String> {
        if definitions.len() > 128 {
            return Err("a program supports up to 128 force models".into());
        }
        let mut bindings = HashMap::new();
        let mut total = 0;
        for (name, d) in definitions {
            let (tool_id, tool) = tools.get(&d.tool).ok_or_else(|| {
                format!("force model {name:?} must match a cutter descriptor in the program")
            })?;
            if tool.shape == Shape::Unsupported || name.trim().is_empty() || name.len() > 128 {
                return Err(
                    "a force model requires a supported cutter and a name of 1–128 bytes".into(),
                );
            }
            if d.teeth.is_empty() || d.teeth.len() > 256 {
                return Err(format!("force model {name:?} needs 1–256 teeth"));
            }
            let stations: usize = d.teeth.iter().map(|t| t.stations.len()).sum();
            total += stations;
            if total > MAX_STATIONS {
                return Err("too many registered edge stations".into());
            }
            let count = d.teeth.len();
            let default_fraction = uniform_passages(&d.teeth).then_some(1.0 / count as f64);
            let mut teeth = Vec::with_capacity(count);
            for edge in d.teeth {
                let mut points = Vec::with_capacity(edge.stations.len());
                for s in edge.stations {
                    let fraction = s.passage_fraction.or(default_fraction).ok_or(
                        "unequally pitched or nonidentical teeth need an explicit passageFraction at each station"
                    )?;
                    if !(fraction > 0.0 && fraction <= 1.0) {
                        return Err("passageFraction must be finite and in (0,1]".into());
                    }
                    if s.radius_mm > tool.radius || s.height_mm > tool.flute_length {
                        return Err(format!("station outside the bounds of cutter for {name:?}"));
                    }
                    points.push(EdgeStation {
                        radius_mm: s.radius_mm,
                        height_mm: s.height_mm,
                        phase_offset_rad: s.phase_offset_rad,
                        normal: s.normal,
                        width_mm: s.width_mm,
                        edge_length_mm: s.edge_length_mm,
                        // Normalize the installed model to 1 mm/rev. Each query
                        // scales its chip thickness at the requested feed and rpm.
                        feed_per_passage_mm: fraction,
                    });
                }
                teeth.push(Tooth {
                    phase_offset_rad: edge.phase_offset_rad,
                    stations: points,
                });
            }
            let model = EdgeForceModel::new(teeth, d.coefficients, d.rotation)?;
            bindings.insert(
                name,
                Binding {
                    tool_id: *tool_id,
                    model,
                    stations,
                },
            );
        }
        Ok(Self { bindings })
    }

    pub(super) fn sample(
        &self,
        program: &EngagementModel,
        index: usize,
        fraction: f64,
        tool_id: Option<usize>,
        q: Query,
        budget: &mut usize,
    ) -> Result<RevolutionLoads, String> {
        let b = self
            .bindings
            .get(&q.model)
            .ok_or_else(|| format!("unknown force model {:?}", q.model))?;
        if tool_id != Some(b.tool_id) {
            return Err("force model is paired with a different cutter descriptor".into());
        }
        if !(1..=MAX_PHASES).contains(&q.phases)
            || ![q.feed_mm_min, q.rpm]
                .iter()
                .all(|x| x.is_finite() && *x > 0.)
        {
            return Err("force requires positive finite feedMmMin/rpm and 1–65536 phases".into());
        }
        let feed_per_rev = q.feed_mm_min / q.rpm;
        if !feed_per_rev.is_finite() || feed_per_rev <= 0.0 {
            return Err("feed per revolution is outside numerical range".into());
        }
        *budget = budget.saturating_add(b.stations.saturating_mul(q.phases));
        if *budget > MAX_WORK {
            return Err(
                "force request exceeds the station × phase budget; use a smaller batch".into(),
            );
        }
        b.model
            .over_revolution_with_feed_scale(program, index, fraction, q.phases, feed_per_rev)
    }
}
