//! Separate stock with a checked or declared purpose from finished-part residuals.
use crate::Bounds;
use camlib::{
    contour::Boundaries,
    material::{Finding, Report},
    motion::{Curve, Motion, MoveKind},
    planar::{ConstructionOptions, PreparedRegion},
    pocket::Operation,
    stream::StreamManifest,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const MAX_WITNESSES: usize = 32;
const Z_MARGIN_MM: f64 = 1e-6;

#[derive(Default)]
pub(super) struct Intent {
    keepouts: Vec<Bounds>,
    skipped_bores: Vec<Bore>,
    through_profiles: Vec<PreparedRegion>,
    tabs: Vec<Tab>,
    held_to: Option<f64>,
    opposite_exterior: Option<(f64, f64)>,
    deferred: Vec<Deferred>,
}

struct Deferred {
    owner: String,
    feature: String,
    text: String,
    fix: Value,
    area: DeferredArea,
}

enum DeferredArea {
    DrillTip(Bore),
    SharpCorners {
        floor: f64,
        top: f64,
        radius: f64,
        corners: Vec<Corner>,
    },
    BlendTransition {
        triangles: Vec<[[f64; 3]; 3]>,
        maximum_residual: f64,
    },
}

#[derive(serde::Deserialize)]
struct Corner {
    xy: [f64; 2],
    inside: [f64; 2],
}

struct Bore {
    center: [f64; 2],
    radius: f64,
    top: f64,
    bottom: f64,
}

struct Tab {
    curve: Curve,
    radius: f64,
    top: f64,
}

impl Intent {
    pub(super) fn new(setup: &Value, calculated: &HashMap<String, Value>) -> Self {
        let keepouts = rows(&setup["fixtures"])
            .filter(|fixture| fixture["kind"] == "keepout" && fixture["appliesTo"] == "all")
            .filter_map(|fixture| {
                Some(Bounds {
                    min: serde_json::from_value(fixture["min"].clone()).ok()?,
                    max: serde_json::from_value(fixture["max"].clone()).ok()?,
                })
            })
            .collect();
        let skipped_bores = rows(&setup["operations"])
            .filter(|op| op["kind"] == "holes")
            .flat_map(|op| {
                let skipped = op["id"].as_str().and_then(|id| calculated.get(id));
                skipped.into_iter().flat_map(move |details| {
                    rows(&details["skippedFeatures"]).map(move |skip| (op, skip))
                })
            })
            .filter_map(|(op, skip)| {
                let reason = skip["reason"].as_str()?;
                reason
                    .starts_with("Hole footprint intersects keep-out")
                    .then_some(())?;
                Some(Bore {
                    center: serde_json::from_value(skip["center"].clone()).ok()?,
                    radius: op["diameter"].as_f64()? / 2.,
                    top: op["top_z"].as_f64()?,
                    bottom: op["bottom_z"].as_f64()?,
                })
            })
            .collect();
        Self {
            keepouts,
            skipped_bores,
            held_to: crate::fixtures::lowest_side_depth(setup),
            ..Default::default()
        }
    }

    pub(super) fn checked_operation(
        &mut self,
        operation: &Operation,
        design: Option<&Value>,
        manifest: &StreamManifest,
        stock_bottom: f64,
        motions: &[Motion],
        calculated: &HashMap<String, Value>,
        opposite_side: bool,
    ) {
        let Some(design) = design else { return };
        let id = operation.id();
        let cuts = || motions.iter().filter(|motion| motion.kind == MoveKind::Cut);
        if opposite_side && let Operation::Roughing(roughing) = operation {
            self.opposite_exterior = Some((
                stock_bottom,
                roughing.floor_z_mm + roughing.bottom_allowance_mm,
            ));
        }
        if let Operation::Drilling(drill) = operation
            && let Some(details) = calculated.get(id)
            && let (Some(tip), Some(open), Some(diameter)) = (
                details["unreachableFlatBottom"]["tipZ"].as_f64(),
                details["unreachableFlatBottom"]["openZ"].as_f64(),
                design["diameter"].as_f64(),
            )
        {
            for (center, feature) in rows(&design["centers"]).zip(rows(&design["features"])) {
                let Some(feature) = feature.as_str() else {
                    continue;
                };
                let Ok(center) = serde_json::from_value::<[f64; 2]>(center.clone()) else {
                    continue;
                };
                if !drill.centers_mm.contains(&center)
                    || !motions.iter().any(|motion| {
                        let end = motion.curve.end();
                        motion.kind == MoveKind::Plunge
                            && end[..2] == center
                            && (end[2] - tip).abs() < Z_MARGIN_MM
                    })
                {
                    continue;
                }
                self.deferred.push(Deferred {
                    owner:id.into(), feature:feature.into(),
                    text:format!("Ø{diameter} mm blind bore floor needs a longer small end mill. The drill leaves its point allowance."),
                    fix:json!({"kind":"drill", "targets":{"features":[feature]}}),
                    area:DeferredArea::DrillTip(Bore { center, radius:diameter / 2., top:open, bottom:tip }),
                });
            }
        }
        if let Operation::Trace(trace) = operation
            && let Some(pocket) = design.get("sharp_pocket")
            && let (Some(floor), Some(top), Some(feature), Some(tool), Ok(corners)) = (
                pocket["floor_z"].as_f64(),
                pocket["top_z"].as_f64(),
                pocket["feature"].as_str(),
                manifest
                    .tools
                    .iter()
                    .find(|tool| tool.id == operation.tool()),
                serde_json::from_value::<Vec<Corner>>(pocket["corners"].clone()),
            )
            && (trace.depth_z_mm - floor).abs() <= 0.05
            && cuts().any(|motion| (motion.curve.end()[2] - trace.depth_z_mm).abs() < Z_MARGIN_MM)
        {
            self.deferred.push(Deferred {
                owner:id.into(), feature:feature.into(),
                text:format!("{feature}: Square internal corners in the open pocket retain cutter-radius stock. Add a corner relief or a smaller rest operation."),
                fix:json!({"kind":"flatFinish", "targets":{"faces":design["target_faces"]}}),
                area:DeferredArea::SharpCorners { floor, top, radius:tool.cutter.diameter_mm / 2., corners },
            });
        }
        if let Operation::Parallel(_) = operation
            && let Some(tool) = manifest
                .tools
                .iter()
                .find(|tool| tool.id == operation.tool())
            && let Some(details) = calculated.get(id)
            && cuts().next().is_some()
        {
            for corner in rows(&details["unreachableBlendTransitions"]) {
                let (Some(face), Some(radius), Ok(triangles)) = (
                    corner["face"].as_u64(),
                    corner["radius"].as_f64(),
                    serde_json::from_value::<Vec<[[f64; 3]; 3]>>(corner["triangles"].clone()),
                ) else {
                    continue;
                };
                self.deferred.push(Deferred {
                    owner:id.into(), feature:format!("face-{face}"),
                    text:format!("Concave floor blend on face {face} needs a longer cutter of Ø{} mm or smaller.", 2. * radius),
                    fix:json!({"kind":"parallel", "targets":{"faces":corner["targets"]}}),
                    area:DeferredArea::BlendTransition { triangles, maximum_residual:tool.cutter.diameter_mm / 2. - radius },
                });
            }
        }
        let Operation::Contour(contour) = operation else {
            return;
        };
        if design["kind"] != "outside_profile" {
            return;
        }
        if contour.boundaries != Boundaries::Outer {
            return;
        }
        let target = contour.floor_z_mm + contour.bottom_allowance_mm;
        let at_depth = |motion: &Motion, z: f64| {
            (motion.curve.start()[2] - z).abs() <= Z_MARGIN_MM
                && (motion.curve.end()[2] - z).abs() <= Z_MARGIN_MM
        };
        if design["user_authored"] != true
            && target <= stock_bottom + Z_MARGIN_MM
            && contour.radial_allowance_mm <= Z_MARGIN_MM
            && contour.limits.is_none()
            && cuts().any(|motion| at_depth(motion, target))
        {
            // Fill holes in the profile region so material in an uncut hole is
            // never treated as a detached exterior offcut.
            let mut silhouette = contour.region.clone();
            for component in &mut silhouette.components {
                component.holes.clear();
            }
            if let Ok(region) = silhouette.prepare(ConstructionOptions::default()) {
                self.through_profiles.push(region);
            }
        }
        if let Some(tabs) = &contour.tabs
            && contour.limits.is_none()
            && let Some(tool) = manifest
                .tools
                .iter()
                .find(|tool| tool.id == operation.tool())
        {
            let top = target + tabs.height_mm;
            // An earlier ordinary stepdown can have the same Z as the tab.
            // Accept only plateaus that interrupt the final-depth cut itself.
            let final_passes = motions
                .split(|motion| !matches!(motion.kind, MoveKind::Cut | MoveKind::Plunge))
                .filter(|pass| {
                    pass.iter()
                        .any(|motion| motion.kind == MoveKind::Cut && at_depth(motion, target))
                });
            self.tabs
                .extend(final_passes.flatten().filter_map(|motion| {
                    (motion.kind == MoveKind::Cut && at_depth(motion, top)).then(|| Tab {
                        curve: motion.curve.clone(),
                        radius: tool.cutter.diameter_mm / 2.,
                        top,
                    })
                }));
        }
    }

    fn permits(&self, finding: &Finding) -> bool {
        let [x0, y0, x1, y1] = finding.xy_mm;
        let [_, stock_top] = finding.actual_height_mm;
        let [_, target_top] = finding.target_height_mm;
        let center = [(x0 + x1) / 2., (y0 + y1) / 2.];
        let cell_radius = (x1 - x0).hypot(y1 - y0) / 2.;
        let definite_top = finding.actual_height_mm[0];
        self.held_to
            .is_some_and(|z| target_top < z && definite_top <= z + Z_MARGIN_MM + 0.001)
            || self.opposite_exterior.is_some_and(|(bottom, floor)| {
                target_top <= bottom + Z_MARGIN_MM && definite_top <= floor + 0.001
            })
            || self.keepouts.iter().any(|bounds| {
                x0 >= bounds.min[0]
                    && y0 >= bounds.min[1]
                    && x1 <= bounds.max[0]
                    && y1 <= bounds.max[1]
                    && target_top >= bounds.min[2] - Z_MARGIN_MM
                    && stock_top <= bounds.max[2] + Z_MARGIN_MM
            })
            || self.skipped_bores.iter().any(|bore| {
                target_top >= bore.bottom - Z_MARGIN_MM
                    && stock_top <= bore.top + Z_MARGIN_MM
                    && distance(center, bore.center) + cell_radius <= bore.radius
            })
            || self.through_profiles.iter().any(|region| {
                region.query(center).is_ok_and(|query| {
                    query
                        .signed_clearance_mm
                        .is_some_and(|d| d + cell_radius + query.uncertainty_mm < 0.)
                })
            })
            || self.tabs.iter().any(|tab| {
                stock_top <= tab.top + Z_MARGIN_MM
                    && path_distance(center, &tab.curve) + cell_radius <= tab.radius
            })
    }
}

impl Deferred {
    fn covers(&self, finding: &Finding) -> bool {
        let [x0, y0, x1, y1] = finding.xy_mm;
        let center = [(x0 + x1) / 2., (y0 + y1) / 2.];
        let half_diagonal = (x1 - x0).hypot(y1 - y0) / 2.;
        let target = finding.target_height_mm[1];
        let actual = finding.actual_height_mm[0];
        match &self.area {
            DeferredArea::DrillTip(bore) => {
                let radial = distance(bore.center, center);
                (target - bore.bottom).abs() < 0.05
                    && radial <= bore.radius
                    && actual
                        <= bore.bottom
                            + (bore.top - bore.bottom)
                                * ((radial + half_diagonal) / bore.radius).min(1.)
                            + 0.01
            }
            DeferredArea::SharpCorners {
                floor,
                top,
                radius,
                corners,
            } => {
                (target - floor).abs() < 0.05
                    && actual <= *top + 0.001
                    && corners.iter().any(|corner| {
                        let [x, y] = std::array::from_fn(|axis| {
                            (center[axis] - corner.xy[axis]) * corner.inside[axis]
                        });
                        x >= 0.
                            && y >= 0.
                            && (radius - x).max(0.).hypot((radius - y).max(0.)) + half_diagonal
                                >= *radius
                            && x < *radius
                            && y < *radius
                    })
            }
            DeferredArea::BlendTransition {
                triangles,
                maximum_residual,
            } => {
                finding.residual_height_mm[0] <= *maximum_residual
                    && triangles.iter().any(|&[a, b, c]| {
                        let [x, y] = center;
                        let u = [b[0] - a[0], b[1] - a[1]];
                        let v = [c[0] - a[0], c[1] - a[1]];
                        let determinant = u[0] * v[1] - u[1] * v[0];
                        if determinant.abs() <= 1e-10 {
                            return false;
                        }
                        let s = ((x - a[0]) * v[1] - (y - a[1]) * v[0]) / determinant;
                        let t = (u[0] * (y - a[1]) - u[1] * (x - a[0])) / determinant;
                        if s < 0. || t < 0. || s + t > 1. {
                            return false;
                        }
                        let z = a[2] + s * (b[2] - a[2]) + t * (c[2] - a[2]);
                        (finding.target_height_mm[0] - 0.001..=target + 0.001).contains(&z)
                    })
            }
        }
    }
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn path_distance(point: [f64; 2], curve: &Curve) -> f64 {
    let start = curve.start();
    let end = curve.end();
    if !matches!(curve, Curve::Line { .. }) {
        // An endpoint is an exact witness on an arc's swept footprint.
        return distance(point, [start[0], start[1]]).min(distance(point, [end[0], end[1]]));
    }
    let delta = [end[0] - start[0], end[1] - start[1]];
    let length_squared = delta[0] * delta[0] + delta[1] * delta[1];
    if length_squared == 0. {
        return distance(point, [start[0], start[1]]);
    }
    let along =
        ((point[0] - start[0]) * delta[0] + (point[1] - start[1]) * delta[1]) / length_squared;
    let along = along.clamp(0., 1.);
    distance(
        point,
        [start[0] + along * delta[0], start[1] + along * delta[1]],
    )
}

#[derive(Default)]
pub(super) struct Review {
    unexplained: usize,
    intentional: usize,
    cells: Sha256,
    witnesses: Vec<([f64; 3], f64)>,
    deferred: std::collections::BTreeMap<usize, (usize, [f64; 3])>,
}

impl Review {
    pub(super) fn observe(&mut self, intent: &Intent, finding: &Finding) {
        if intent.permits(finding) {
            self.intentional += 1;
            return;
        }
        if let Some(index) = intent.deferred.iter().position(|area| area.covers(finding)) {
            let [x0, y0, x1, y1] = finding.xy_mm;
            let point = [(x0 + x1) / 2., (y0 + y1) / 2., finding.actual_height_mm[1]];
            self.deferred.entry(index).or_insert((0, point)).0 += 1;
            return;
        }
        self.unexplained += 1;
        self.cells.update(finding.cell_index.to_le_bytes());
        if self.witnesses.len() < MAX_WITNESSES {
            let [x0, y0, x1, y1] = finding.xy_mm;
            let point = [(x0 + x1) / 2., (y0 + y1) / 2., finding.actual_height_mm[1]];
            self.witnesses.push((point, finding.residual_height_mm[0]));
        }
    }

    pub(super) fn summary(&self) -> Value {
        let deferred: usize = self.deferred.values().map(|(count, _)| count).sum();
        json!({"unaddressed_definite_cells":self.unexplained,"intentional_definite_cells":self.intentional,"deferred_definite_cells":deferred})
    }

    pub(super) fn append_problems(
        &self,
        setup: &Value,
        report: &Report,
        problems: &mut Vec<Value>,
        intent: &Intent,
    ) {
        for (&index, &(count, point)) in &self.deferred {
            let area = &intent.deferred[index];
            let mut finding =
                crate::problems::problem("left", &area.owner, None, Some(point), None, &area.text);
            finding["severity"] = json!("note");
            finding["residualCells"] = json!(count);
            let mut patch = area.fix.clone();
            patch["setup"] = setup.clone();
            finding["fix"] = json!({"label":"Add op", "patch":patch});
            finding["feature"] = json!(area.feature);
            problems.push(finding);
        }
        if self.unexplained == 0 {
            return;
        }
        let mut identity = self.cells.clone();
        identity.update(setup.as_str().unwrap_or_default());
        identity.update(&report.stock_sha256);
        identity.update(&report.target_sha256);
        let review = format!("{:x}", identity.finalize());
        let message = if self.unexplained == 1 {
            "Unaddressed stock remains at 1 location on the finished part".into()
        } else {
            format!(
                "Unaddressed stock remains at {} locations on the finished part",
                self.unexplained
            )
        };
        for &(point, depth) in &self.witnesses {
            let mut problem =
                crate::problems::problem("left", "", None, Some(point), Some(depth), &message);
            problem["severity"] = json!("warning");
            problem["blocksPost"] = json!(true);
            problem["stockReview"] = json!(review);
            problem["residualCells"] = json!(self.unexplained);
            problems.push(problem);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use camlib::material::{Assessment, FootprintClass};
    use camlib::planar::PlanarRegion;

    fn cell(x: f64, y: f64, target: f64, stock: f64) -> Finding {
        Finding {
            cell_index: 0,
            xy_mm: [x, y, x + 0.25, y + 0.25],
            target_class: FootprintClass::Inside,
            actual_height_mm: [stock; 2],
            target_height_mm: [target; 2],
            residual_height_mm: [stock - target; 2],
            gouge_height_mm: [0.; 2],
            residual: Assessment::DefiniteExcess,
            gouge: Assessment::WithinTolerance,
        }
    }

    #[test]
    fn keepouts_are_spatial_and_only_recorded_skipped_holes_extend_them() {
        let setup = json!({
            "fixtures":[
                {"kind":"keepout","appliesTo":"all","min":[0.,0.,0.],"max":[3.,3.,2.]},
                {"kind":"keepout","appliesTo":["drill"],"min":[5.,5.,0.],"max":[9.,9.,2.]}
            ],
            "operations":[{"id":"drill","kind":"holes","diameter":2.,"top_z":2.,"bottom_z":0.}]
        });
        let calculated = HashMap::from([(
            "drill".into(),
            json!({
                "skippedFeatures":[{"center":[6.,6.],"reason":"Hole footprint intersects keep-out K1"}]
            }),
        )]);
        let intent = Intent::new(&setup, &calculated);
        assert!(intent.permits(&cell(2., 2., 0., 2.)));
        assert!(intent.permits(&cell(6., 6., 0., 2.)));
        assert!(!intent.permits(&cell(8., 8., 0., 2.)));
        assert!(!intent.permits(&cell(2.9, 2., 0., 2.)));
        assert!(!intent.permits(&cell(2., 2., -1., 2.)));
        assert!(!intent.permits(&cell(2., 2., 0., 2.5)));
    }

    #[test]
    fn profile_offcuts_and_tab_stock_do_not_waive_material_inside_the_profile() {
        let region = PlanarRegion::circle("Outside profile", [0., 0.], 5.)
            .unwrap()
            .prepare(ConstructionOptions::default())
            .unwrap();
        let intent = Intent {
            through_profiles: vec![region],
            tabs: vec![Tab {
                curve: Curve::Line {
                    start: [4., 0., 0.5],
                    end: [4., 2., 0.5],
                },
                radius: 0.5,
                top: 0.5,
            }],
            ..Default::default()
        };
        assert!(intent.permits(&cell(6., 0., 0., 2.)));
        assert!(intent.permits(&cell(4., 1., 0., 0.5)));
        assert!(!intent.permits(&cell(1., 1., 0., 0.5)));
        assert!(!intent.permits(&cell(4., 1., 0., 0.75)));
        assert!(!intent.permits(&cell(4.9, 0., 0., 0.75)));
    }

    #[test]
    fn grip_and_opposite_envelope_only_defer_stock_at_their_depths() {
        let intent = Intent {
            held_to: Some(-20.),
            opposite_exterior: Some((-26., -7.)),
            ..Default::default()
        };
        assert!(intent.permits(&cell(0., 0., -25., -20.)));
        assert!(!intent.permits(&cell(0., 0., -25., -19.8)));
        assert!(intent.permits(&cell(0., 0., -26., -7.)));
        assert!(!intent.permits(&cell(0., 0., -25., -7.)));
        assert!(!intent.permits(&cell(0., 0., -26., -6.8)));
    }

    #[test]
    fn counts_proven_leftovers_past_the_display_cap() {
        let intent = Intent::default();
        let mut review = Review::default();
        for i in 0..MAX_WITNESSES + 5 {
            let mut finding = cell(0., 0., 0., 1.);
            finding.cell_index = i as u32;
            review.observe(&intent, &finding);
        }
        assert_eq!(
            review.summary()["unaddressed_definite_cells"],
            MAX_WITNESSES + 5
        );
        assert_eq!(review.witnesses.len(), MAX_WITNESSES);
    }
}
