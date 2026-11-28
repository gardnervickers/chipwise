//! Translate physical fixture geometry into constraints for the native planner.
use camlib::{
    limits::{Limits, LinkGuard, REGION_CLEARANCE},
    motion::{Curve, Motion, MoveKind},
    planar::{Boolean, ConstructionOptions, PlanarRegion},
    tool::ToolAssembly,
};
use serde_json::{Value, json};
use std::collections::HashMap;

fn verification_margin() -> f64 {
    let options = camlib::verification::Options::default();
    options.spatial_resolution_mm + 2. * options.tolerance_mm
}

/// A single conservative footprint per fixture keeps camlib's avoid-area count
/// unchanged. Camlib already offsets the footprint for the cutter radius.
pub(crate) fn avoid_area(fixture: &Value, tool: Option<&ToolAssembly>, floor: f64) -> Value {
    let mut area = fixture["avoid"].clone();
    let margin = verification_margin();
    let top = area["top_z_mm"].as_f64().expect("resolved fixture top") + margin;
    area["top_z_mm"] = json!(top);
    let reach = top - floor + REGION_CLEARANCE;
    let pad = margin + tool.map_or(0., |tool| assembly_pad(tool, reach));
    if pad > 0. {
        let vertices = area["region"]["components"][0]["outer"]["vertices"]
            .as_array_mut()
            .expect("resolved rectangular fixture");
        for (i, vertex) in vertices.iter_mut().enumerate() {
            let x = vertex[0].as_f64().expect("resolved fixture X");
            let y = vertex[1].as_f64().expect("resolved fixture Y");
            vertex[0] = json!(x + if i == 0 || i == 3 { -pad } else { pad });
            vertex[1] = json!(y + if i < 2 { -pad } else { pad });
        }
    }
    area
}

fn assembly_pad(tool: &ToolAssembly, reach: f64) -> f64 {
    let cutter = &tool.cutter;
    let radius = cutter.diameter_mm / 2.;
    let shoulder =
        cutter.cutting_length_mm + cutter.neck.as_ref().map_or(0., |neck| neck.length_mm);
    let mut widest = radius;
    if let Some(neck) = &cutter.neck
        && reach >= cutter.cutting_length_mm
    {
        widest = widest.max(neck.diameter_mm / 2.);
    }
    if reach >= shoulder && shoulder < tool.stickout_mm {
        widest = widest.max(cutter.shank_diameter_mm / 2.);
    }
    for section in tool
        .holders
        .iter()
        .filter(|section| reach >= section.z_min_mm)
    {
        widest = widest.max(section.radius_min_mm).max(section.radius_max_mm);
    }
    widest - radius
}

pub(crate) fn hole_holder_clearance_top(
    scoped_fixtures: &[&Value],
    operation: &Value,
    tool: &Value,
    stock_top: f64,
) -> f64 {
    let Some(centers) = operation["centers_mm"].as_array() else {
        return stock_top;
    };
    let (Some(diameter), Some(holder_diameter)) =
        (tool["diameter"].as_f64(), tool["holder_diameter"].as_f64())
    else {
        return stock_top;
    };
    let orbit = operation["diameter_mm"]
        .as_f64()
        .map_or(0., |hole| (hole - diameter).max(0.) / 2.);
    let holder_radius = holder_diameter / 2.;
    let margin = verification_margin();
    // The holder follows each hole center or its helical orbit. Extend only
    // tools whose holders project over a fixture in the operation's scope.
    scoped_fixtures
        .iter()
        .filter_map(|fixture| {
            let top = fixture["max"][2].as_f64().expect("resolved fixture top") + margin;
            if top <= stock_top {
                return None;
            }
            centers
                .iter()
                .filter_map(|center| Some([center[0].as_f64()?, center[1].as_f64()?]))
                .any(|xy| xy_box_distance(fixture, xy, margin) <= holder_radius + orbit)
                .then_some(top)
        })
        .fold(stock_top, f64::max)
}

fn xy_box_distance(fixture: &Value, xy: [f64; 2], margin: f64) -> f64 {
    let [dx, dy] = std::array::from_fn(|axis| {
        let lo = fixture["min"][axis]
            .as_f64()
            .expect("resolved fixture minimum");
        let hi = fixture["max"][axis]
            .as_f64()
            .expect("resolved fixture maximum");
        (lo - margin - xy[axis]).max(xy[axis] - hi - margin).max(0.)
    });
    dx.hypot(dy)
}

/// Check the outside cutter's swept band against supports at the cut depth.
/// Native contour limits independently trim or refuse any obstructed path.
pub(crate) fn profile_parallel_conflicts<'a>(
    fixtures: &[&'a Value],
    profile: &Value,
    diameter: f64,
    floor: f64,
) -> Result<Vec<&'a str>, String> {
    let parallels = fixtures.iter().copied().filter(|fixture| {
        fixture["kind"] == "parallel"
            && fixture["max"][2]
                .as_f64()
                .is_some_and(|top| floor <= top + verification_margin())
    });
    if parallels.clone().next().is_none() {
        return Ok(Vec::new());
    }
    let prepare = |value: &Value| {
        serde_json::from_value::<PlanarRegion>(value.clone())
            .map_err(|error| error.to_string())?
            .prepare(ConstructionOptions::default())
    };
    let region = prepare(&profile["region"])?;
    let radial = profile["radial_allowance_mm"].as_f64().unwrap_or(0.);
    let offset = radial
        + region.summary().boundary_error_mm
        + profile["boundary_tolerance_mm"].as_f64().unwrap_or(0.) / 2.;
    let margin = verification_margin();
    // The planar kernel uses negative distances to expand the part region.
    let inner = if offset > margin {
        Some(region.offset_prepared(-(offset - margin))?)
    } else {
        None
    };
    let outer = region.offset_prepared(-(offset + diameter + margin))?;
    let band = outer.region().boolean_prepared(
        inner.as_ref().map_or(&region, |offset| offset.region()),
        Boolean::Difference,
    )?;
    let mut conflicts = Vec::new();
    for fixture in parallels {
        let footprint = prepare(&fixture["avoid"]["region"])?;
        let hit = band.region().boolean(&footprint, Boolean::Intersection)?;
        if hit.after_components > 0
            && let Some(label) = fixture["label"].as_str()
        {
            conflicts.push(label);
        }
    }
    Ok(conflicts)
}

/// Link at the normal retract above the stock except where the complete tool
/// can meet a fixture. Recessed holes can use a lower R plane for the axial
/// stroke while retaining this higher plane for the lateral traverse.
pub(crate) fn hole_traverse_heights(
    operation: &Value,
    tool: &ToolAssembly,
    fixtures: &[&Value],
    keepouts: &[Value],
    retract: f64,
    clearance: f64,
) -> Result<Vec<f64>, String> {
    let centers = operation["centers_mm"]
        .as_array()
        .ok_or("missing hole centers")?;
    let limits = Limits {
        contain: None,
        avoid: keepouts
            .iter()
            .cloned()
            .chain(
                fixtures
                    .iter()
                    .map(|fixture| avoid_area(fixture, Some(tool), retract)),
            )
            .map(serde_json::from_value)
            .collect::<Result<_, _>>()
            .map_err(|error| error.to_string())?,
    };
    let guard = LinkGuard::new(Some(&limits), tool, 1e-5)?;
    centers
        .windows(2)
        .map(|centers| {
            let position = |center: &Value| {
                let xy = crate::job::point2(center)?;
                Ok::<_, String>([xy[0], xy[1], retract])
            };
            let link = Motion {
                id: 1,
                operation: operation["id"].as_str().unwrap_or_default().into(),
                tool: tool.id.clone(),
                curve: Curve::Line {
                    start: position(&centers[0])?,
                    end: position(&centers[1])?,
                },
                kind: MoveKind::Rapid,
                feed_mm_min: None,
            };
            Ok(
                if guard
                    .as_ref()
                    .is_some_and(|guard| guard.check(&link).is_err())
                {
                    clearance
                } else {
                    retract
                },
            )
        })
        .collect()
}

pub(crate) struct SkippedHole {
    pub feature: Option<String>,
    center: [f64; 2],
    pub reason: String,
}

impl SkippedHole {
    fn json(&self) -> Value {
        json!({"feature":self.feature,"center":self.center.map(crate::plan::r),"reason":self.reason,"source":"job","status":"skipped"})
    }
}

pub(crate) fn skipped_json(skipped: &[SkippedHole]) -> Value {
    Value::Array(skipped.iter().map(SkippedHole::json).collect())
}

/// Cut footprints are the same disks checked by camlib. Account for the full
/// drill tip on a full-diameter depth. A deferred pilot also defers its thread.
pub(crate) fn filter_holes(
    scoped_fixtures: &[&Value],
    geometry: &Value,
    operation: &mut Value,
    cutter_diameter: f64,
    drill_tip: f64,
    deferred_pilots: &HashMap<String, String>,
) -> Result<Vec<SkippedHole>, String> {
    let (diameter, floor) = match operation["kind"].as_str() {
        Some("drilling") => {
            let tip = if operation["depth_reference"] == "full_diameter" {
                drill_tip
            } else {
                0.
            };
            (
                Some(cutter_diameter),
                operation["depth_z_mm"].as_f64().map(|z| z - tip),
            )
        }
        Some("bore") => (
            operation["diameter_mm"].as_f64(),
            operation["floor_z_mm"].as_f64(),
        ),
        Some("thread_mill") => (
            operation["diameter_mm"].as_f64(),
            operation["bottom_z_mm"].as_f64(),
        ),
        Some("tapping") => (Some(cutter_diameter), operation["depth_z_mm"].as_f64()),
        _ => return Ok(Vec::new()),
    };
    let needs_pilot = matches!(operation["kind"].as_str(), Some("thread_mill" | "tapping"));
    let keepouts = scoped_fixtures
        .iter()
        .filter(|item| item["kind"] == "keepout" || item["kind"] == "parallel");
    if keepouts.clone().next().is_none() && (!needs_pilot || deferred_pilots.is_empty()) {
        return Ok(Vec::new());
    }
    let radius = diameter.ok_or("hole diameter is missing")? / 2.;
    let floor = floor.ok_or("hole depth is missing")?;
    let tolerance = operation["tolerance_mm"].as_f64().unwrap_or(1e-5);
    let mut keep = Vec::new();
    let mut skipped = Vec::new();
    for (i, center) in operation["centers_mm"]
        .as_array()
        .ok_or("hole centers must be an array")?
        .iter()
        .enumerate()
    {
        let xy: [f64; 2] = serde_json::from_value(center.clone())
            .map_err(|err| format!("invalid hole center: {err}"))?;
        let feature = geometry["features"][i].as_str();
        let reason = if needs_pilot {
            feature
                .and_then(|f| deferred_pilots.get(f))
                .map(|reason| format!("Pilot deferred. {reason}"))
        } else {
            None
        }
        .or_else(|| {
            keepouts.clone().find_map(|fixture| {
                let margin = verification_margin();
                let top = fixture["max"][2].as_f64().expect("resolved fixture top") + margin;
                if floor > top + tolerance {
                    return None;
                }
                let label = fixture["label"].as_str().expect("resolved fixture label");
                (xy_box_distance(fixture, xy, margin) <= radius + 2. * tolerance).then(|| {
                    if fixture["kind"] == "parallel" {
                        format!("Hole breakthrough lies over parallel {label}. Move the parallel or change the setup.")
                    } else {
                        format!("Hole footprint intersects keep-out {label}")
                    }
                })
            })
        });
        if let Some(reason) = reason {
            skipped.push(SkippedHole {
                feature: feature.map(str::to_owned),
                center: xy,
                reason,
            });
        } else {
            keep.push(center.clone());
        }
    }
    if !skipped.is_empty() {
        operation["centers_mm"] = json!(keep);
    }
    Ok(skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hole_link_crossing_a_keepout_uses_clearance() {
        let tool: ToolAssembly = serde_json::from_value(json!({
            "id":"drill",
            "cutter":{
                "id":"drill","name":"Drill","shape":{"kind":"flat"},
                "diameter_mm":4.,"cutting_length_mm":12.,"overall_length_mm":40.,
                "shank_diameter_mm":4.,"flutes":2,"center_cutting":true,"material":"carbide"
            },
            "stickout_mm":15.,"gauge_length_mm":25.,"holders":[]
        }))
        .unwrap();
        let operation = json!({"id":"holes","centers_mm":[[0.,0.],[8.,0.],[24.,0.]]});
        let keepout = json!({
            "region":{
                "version":1,"units":"mm","name":"hold-down",
                "components":[{"outer":{"vertices":[[13.,-2.,0.],[17.,-2.,0.],[17.,2.,0.],[13.,2.,0.]]},"holes":[]}],
                "boundary_error_mm":0.
            },
            "top_z_mm":20.
        });
        assert_eq!(
            hole_traverse_heights(&operation, &tool, &[], &[keepout], 2., 25.).unwrap(),
            [2., 25.]
        );
    }

    #[test]
    fn tapping_defers_a_skipped_pilot_and_respects_its_own_keepout() {
        let keepout = json!({
            "kind":"keepout","label":"Protected surface",
            "min":[18.,-3.,-10.],"max":[22.,3.,0.]
        });
        let geometry = json!({"features":["A","B","C"]});
        let mut tap = json!({
            "id":"tap","kind":"tapping","depth_z_mm":-5.,
            "centers_mm":[[0.,0.],[10.,0.],[20.,0.]]
        });
        let deferred = HashMap::from([("A".into(), "Pilot crosses a keep-out".into())]);
        let skipped = filter_holes(&[&keepout], &geometry, &mut tap, 5., 0., &deferred).unwrap();
        assert_eq!(tap["centers_mm"], json!([[10., 0.]]));
        assert_eq!(skipped[0].feature.as_deref(), Some("A"));
        assert!(skipped[0].reason.starts_with("Pilot deferred"));
        assert_eq!(skipped[1].feature.as_deref(), Some("C"));
        assert!(skipped[1].reason.contains("Protected surface"));
    }
}
