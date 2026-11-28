//! Separate stock with a checked or declared purpose from finished-part residuals.
use crate::Bounds;
use camlib::{
    contour::Boundaries,
    material::{Finding, FootprintClass, Report},
    motion::{Curve, Motion, MoveKind},
    planar::{ConstructionOptions, PreparedRegion},
    pocket::Operation,
    stock::Stock,
    stream::StreamManifest,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    num::NonZeroUsize,
};

const Z_MARGIN_MM: f64 = 1e-6;

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    origin: [f64; 3],
    rotation: [[f64; 3]; 3],
}

impl Frame {
    pub(super) fn from_setup(setup: &Value) -> Option<Self> {
        Some(Self {
            origin: serde_json::from_value(setup["origin_model"].clone()).ok()?,
            rotation: serde_json::from_value(setup["rotation"].clone()).ok()?,
        })
    }
}

/// The grid expressed in model coordinates along the setup's axes. Changing
/// the work zero alone preserves these positions.
struct RegionGrid {
    dimensions: [usize; 2],
    origin: [f64; 3],
    pitch: [f64; 2],
    rotation: [[f64; 3]; 3],
}

impl RegionGrid {
    fn new(stock: &Stock, frame: Option<Frame>) -> Self {
        let frame = frame.unwrap_or(Frame {
            origin: [0.; 3],
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        });
        let origin: [f64; 3] = frame
            .rotation
            .map(|axis| axis.into_iter().zip(frame.origin).map(|(a, b)| a * b).sum());
        Self {
            dimensions: stock.dimensions(),
            origin: std::array::from_fn(|i| {
                origin[i] + if i < 2 { stock.spec().min_mm[i] } else { 0. }
            }),
            pitch: stock.cell_widths_mm(),
            rotation: frame.rotation,
        }
    }
}

fn hash_coordinates(hash: &mut Sha256, values: impl IntoIterator<Item = f64>) {
    // Normalize floating-point noise from work-frame translation at a
    // resolution well below the checked stock comparison tolerance.
    for value in values {
        hash.update(((value * 1e6).round() as i64).to_le_bytes());
    }
}

/// A flipped setup bounds removal from the other end of each stock column.
/// Transverse setups cannot provide that bound with an upper height field.
pub(crate) struct OppositeStock<'a> {
    stock: &'a Stock,
    rotation: [[f64; 3]; 3],
    shift: [f64; 3],
}

impl<'a> OppositeStock<'a> {
    pub(super) fn new(current: Frame, other: Frame, stock: &'a Stock) -> Option<Self> {
        let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum();
        let rotation = other
            .rotation
            .map(|row| current.rotation.map(|axis| dot(row, axis)));
        if rotation[2] != [0., 0., -1.] {
            return None;
        }
        let delta = std::array::from_fn(|i| current.origin[i] - other.origin[i]);
        let shift = other.rotation.map(|row| dot(row, delta));
        Some(Self {
            stock,
            rotation,
            shift,
        })
    }

    fn clears(&self, xy: [f64; 4], target: f64, upper: f64) -> bool {
        let corners = [
            [xy[0], xy[1]],
            [xy[0], xy[3]],
            [xy[2], xy[1]],
            [xy[2], xy[3]],
        ];
        let spec = self.stock.spec();
        let limit = self.shift[2] - upper;
        if limit < spec.min_mm[2] - Z_MARGIN_MM
            || self.shift[2] - target > spec.max_mm[2] + Z_MARGIN_MM
        {
            return false;
        }
        let step = self.stock.cell_widths_mm();
        let [width, height] = self.stock.dimensions();
        let mut ranges = [0..0, 0..0];
        for (axis, size) in [width, height].into_iter().enumerate() {
            let row = self.rotation[axis];
            let positions = corners.map(|p| self.shift[axis] + row[0] * p[0] + row[1] * p[1]);
            let lo = positions.into_iter().fold(f64::INFINITY, f64::min);
            let hi = positions.into_iter().fold(f64::NEG_INFINITY, f64::max);
            if lo < spec.min_mm[axis] - Z_MARGIN_MM || hi > spec.max_mm[axis] + Z_MARGIN_MM {
                return false;
            }
            let min = ((lo - spec.min_mm[axis] - Z_MARGIN_MM) / step[axis]).floor() as usize;
            let max = ((hi - spec.min_mm[axis] + Z_MARGIN_MM) / step[axis]).ceil() as usize;
            ranges[axis] = min.min(size - 1)..max.clamp(1, size);
        }
        let [xs, ys] = ranges;
        ys.into_iter().all(|y| {
            self.stock.cells()[y * width + xs.start..y * width + xs.end]
                .iter()
                .all(|cell| cell.upper_mm <= limit + Z_MARGIN_MM)
        })
    }
}

#[derive(Default)]
pub(super) struct Intent {
    keepouts: Vec<Bounds>,
    skipped_bores: Vec<Bore>,
    through_profiles: Vec<PreparedRegion>,
    tabs: Vec<Tab>,
    held_to: Option<f64>,
    opposite_exterior: Option<(f64, f64)>,
    deferred: Vec<Deferred>,
    thread_sweeps: Vec<super::thread_stock::Sweep>,
}

struct Deferred {
    owner: String,
    feature: String,
    text: String,
    fix: Value,
    blocks_post: bool,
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
    CutterReach {
        floor: f64,
        maximum_stock_z: f64,
        region: Option<PreparedRegion>,
        exterior: bool,
    },
    ScopedFinish {
        region: PreparedRegion,
        requested_floor: f64,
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
    pub(super) fn prioritize(&mut self) {
        self.deferred.sort_by_key(|area| {
            (
                !matches!(area.area, DeferredArea::BlendTransition { .. }),
                !area.blocks_post,
            )
        });
    }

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
        if let Operation::ThreadMill(thread) = operation
            && thread.internal
            && matches!(design["kind"].as_str(), Some("tap" | "thread"))
            && let Some(tool) = manifest.tools.iter().find(|tool| tool.id == thread.tool)
        {
            self.thread_sweeps.push(super::thread_stock::Sweep::new(
                thread,
                tool,
                motions,
                manifest.sweep,
            ));
        }
        if let Some(limit) = calculated
            .get(id)
            .and_then(|details| details.get("reachLimit"))
            && let (Some(requested), Some(floor), Some(maximum_stock_z)) = (
                limit["requested"].as_f64(),
                limit["floor"].as_f64(),
                limit["top"].as_f64(),
            )
            && cuts().next().is_some()
        {
            let mut region: Option<camlib::planar::PlanarRegion> =
                serde_json::from_value(limit["region"].clone()).unwrap_or_default();
            let exterior = matches!(operation, Operation::Contour(_));
            if let Operation::Contour(contour) = operation {
                let mut silhouette = contour.region.clone();
                for component in &mut silhouette.components {
                    component.holes.clear();
                }
                region = Some(silhouette);
            }
            let region =
                region.and_then(|region| region.prepare(ConstructionOptions::default()).ok());
            if !(exterior || limit["region"].is_object()) || region.is_some() {
                let kind = limit["kind"]
                    .as_str()
                    .or_else(|| design["kind"].as_str())
                    .unwrap_or("roughing");
                let kind = if kind == "rest" { "rest_finish" } else { kind };
                let mut fix = json!({"kind":kind, "after":design["id"]});
                if limit["faces"]
                    .as_array()
                    .is_some_and(|faces| !faces.is_empty())
                {
                    fix["targets"] = json!({"faces":limit["faces"]});
                }
                if requested >= stock_bottom {
                    fix["params"] = json!({"floorZ":requested});
                }
                let blocks_post = limit["isSurfaceFinish"] == true;
                let (text, area) = if blocks_post && let Some(region) = region {
                    (
                        calculated[id]["finishReachWarning"]
                            .as_str()
                            .unwrap_or_default()
                            .into(),
                        DeferredArea::ScopedFinish {
                            region,
                            requested_floor: requested,
                        },
                    )
                } else {
                    (
                        format!(
                            "Cutter reach limits this cut to Z {floor:.2} mm. Add an operation with a longer cutter to remove stock below it."
                        ),
                        DeferredArea::CutterReach {
                            floor,
                            maximum_stock_z,
                            region,
                            exterior,
                        },
                    )
                };
                self.deferred.push(Deferred {
                    owner: id.into(),
                    feature: format!("{id}-reach"),
                    text,
                    fix,
                    blocks_post,
                    area,
                });
            }
        }
        if opposite_side && let Operation::Roughing(roughing) = operation {
            self.opposite_exterior = Some((
                stock_bottom,
                roughing.floor_z_mm + roughing.bottom_allowance_mm,
            ));
        }
        if let Operation::Drilling(drill) = operation
            && let Some(details) = calculated.get(id)
            && let (Some(tip), Some(open), Some(diameter)) = (
                details["flatBottomCleanup"]["tipZ"].as_f64(),
                details["flatBottomCleanup"]["openZ"].as_f64(),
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
                let mut fix = json!({"kind":"bore", "after":id, "targets":{"features":[feature]}});
                let text = if let Some(tool) = details["flatBottomCleanup"]["tool"].as_str() {
                    fix["toolId"] = json!(tool);
                    format!(
                        "Ø{diameter} mm blind bore floor retains drill-tip stock. Add a helical floor cleanup with {tool}."
                    )
                } else {
                    format!(
                        "Ø{diameter} mm blind bore floor retains drill-tip stock. Add a longer small flat end mill for helical cleanup."
                    )
                };
                self.deferred.push(Deferred {
                    owner: id.into(),
                    feature: feature.into(),
                    text,
                    fix,
                    blocks_post: false,
                    area: DeferredArea::DrillTip(Bore {
                        center,
                        radius: diameter / 2.,
                        top: open,
                        bottom: tip,
                    }),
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
                blocks_post: false,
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
                    text:format!("Inside floor blend on face {face} needs a ball or corner-radius cutter of Ø{} mm or smaller that reaches Z {} mm.", 2. * radius, corner["floor"]),
                    fix:corner["repair"].clone(),
                    blocks_post: true,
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

    pub(super) fn thread_allowances(
        &self,
        stock: &Stock,
        cancel: &impl camlib::stock::CancelSignal,
    ) -> Result<Vec<super::thread_stock::Allowance>, String> {
        if self.thread_sweeps.is_empty() {
            return Ok(Vec::new());
        }
        // Sweep on an uncut copy to isolate these intentional cuts from any
        // material removed by other operations in the same cells.
        let blank = Stock::new(stock.spec().clone())?;
        self.thread_sweeps
            .iter()
            .map(|sweep| {
                sweep.prepare(&blank, cancel).map_err(|error| {
                    format!("Thread sweep allowance could not be certified: {error}")
                })
            })
            .collect()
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
            DeferredArea::CutterReach {
                floor,
                maximum_stock_z,
                region,
                exterior,
            } => {
                target < *floor - Z_MARGIN_MM
                    && actual <= *maximum_stock_z
                    && region.as_ref().is_none_or(|region| {
                        region.query(center).is_ok_and(|query| {
                            query.signed_clearance_mm.is_some_and(|d| {
                                if *exterior {
                                    d < 0.
                                } else {
                                    d >= -half_diagonal
                                }
                            })
                        })
                    })
            }
            DeferredArea::ScopedFinish { region, requested_floor } => {
                finding.target_class != FootprintClass::Outside
                    && target >= *requested_floor - Z_MARGIN_MM
                    && region.query(center).is_ok_and(|query| {
                        query
                            .signed_clearance_mm
                            .is_some_and(|d| d >= -half_diagonal)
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

#[derive(Clone, Default)]
pub(super) struct Review {
    grid: HashMap<usize, ResidualCell>,
    unexplained: usize,
    intentional: usize,
    deferred: usize,
    opposing_setup: usize,
    cells: Sha256,
}

#[derive(Clone, Copy)]
struct ResidualCell {
    deferred_area: Option<NonZeroUsize>,
    target: [f64; 2],
    actual: [f64; 2],
}

struct Region {
    xy: [usize; 4],
    z: [f64; 2],
    depth: f64,
    cells: usize,
    fingerprint: Sha256,
}

struct RegionFinding {
    region: Region,
    count: usize,
    area: Option<NonZeroUsize>,
}

impl Region {
    fn include(&mut self, x: usize, y: usize, target: f64, top: f64) {
        self.xy = [
            self.xy[0].min(x),
            self.xy[1].min(y),
            self.xy[2].max(x + 1),
            self.xy[3].max(y + 1),
        ];
        self.z = [self.z[0].min(target), self.z[1].max(top)];
        self.depth = self.depth.max(top - target);
        self.cells += 1;
    }
}

fn add_region(
    findings: &mut Vec<RegionFinding>,
    candidates: &mut HashMap<(Option<NonZeroUsize>, usize, usize), Vec<usize>>,
    region: Region,
    area: Option<NonZeroUsize>,
) {
    let mut group = None;
    if region.depth < 1. {
        // Explicit repair areas already refer to one feature. For general
        // stock warnings, group only local footprints on the same surface.
        let (x, y) = if area.is_some() {
            (0, 0)
        } else {
            (region.xy[0] / 16, region.xy[1] / 16)
        };
        let nearby = candidates.entry((area, x, y)).or_default();
        group = nearby.iter().copied().find(|&index| {
            let other = &findings[index].region;
            area.is_some()
                || ((region.z[0] - other.z[0]).abs() <= 0.1
                    && (region.z[1] - other.z[1]).abs() <= 0.2
                    && (0..2).all(|axis| {
                        region.xy[axis] <= other.xy[axis + 2] + 2
                            && other.xy[axis] <= region.xy[axis + 2] + 2
                    }))
        });
        if group.is_none() {
            nearby.push(findings.len());
        }
    }
    if let Some(index) = group {
        let finding = &mut findings[index];
        let other = &mut finding.region;
        for axis in 0..2 {
            other.xy[axis] = other.xy[axis].min(region.xy[axis]);
            other.xy[axis + 2] = other.xy[axis + 2].max(region.xy[axis + 2]);
        }
        other.z = [other.z[0].min(region.z[0]), other.z[1].max(region.z[1])];
        other.depth = other.depth.max(region.depth);
        other.cells += region.cells;
        other.fingerprint.update(region.fingerprint.finalize());
        finding.count += 1;
    } else {
        findings.push(RegionFinding {
            region,
            count: 1,
            area,
        });
    }
}

impl Review {
    pub(super) fn observe(&mut self, intent: &Intent, finding: &Finding) {
        if intent.permits(finding) {
            self.intentional += 1;
            return;
        }
        let deferred_area = intent.deferred.iter().position(|area| area.covers(finding));
        if deferred_area.is_some() {
            self.deferred += 1;
        } else {
            self.unexplained += 1;
            self.cells.update(finding.cell_index.to_le_bytes());
        }
        self.grid.insert(
            finding.cell_index as usize,
            ResidualCell {
                deferred_area: deferred_area.and_then(|index| NonZeroUsize::new(index + 1)),
                target: finding.target_height_mm,
                actual: finding.actual_height_mm,
            },
        );
    }

    pub(super) fn summary(&self) -> Value {
        json!({"unaddressed_definite_cells":self.unexplained,"intentional_definite_cells":self.intentional,
            "deferred_definite_cells":self.deferred, "cleared_by_opposing_setup_cells":self.opposing_setup})
    }

    pub(super) fn exclude_cleared_margin(&mut self, stock: &Stock, others: &[OppositeStock<'_>]) {
        if others.is_empty() {
            return;
        }
        let [width, _] = stock.dimensions();
        let [dx, dy] = stock.cell_widths_mm();
        let [x0, y0, bottom] = stock.spec().min_mm;
        self.grid.retain(|&index, cell| {
            // Only the blank margin (no target material above the stock floor)
            // is eligible. The opposite height field cannot prove inner voids.
            if cell.target[1] > bottom + Z_MARGIN_MM {
                return true;
            }
            let x = (index % width) as f64;
            let y = (index / width) as f64;
            let xy = [
                x0 + x * dx,
                y0 + y * dy,
                x0 + (x + 1.) * dx,
                y0 + (y + 1.) * dy,
            ];
            if !others
                .iter()
                .any(|other| other.clears(xy, cell.target[1], stock.cells()[index].upper_mm))
            {
                return true;
            }
            self.opposing_setup += 1;
            if cell.deferred_area.is_some() {
                self.deferred -= 1;
            } else {
                self.unexplained -= 1;
            }
            false
        });
        if self.opposing_setup > 0 {
            self.cells = Sha256::new();
            let mut remaining: Vec<_> = self
                .grid
                .iter()
                .filter_map(|(&i, cell)| cell.deferred_area.is_none().then_some(i as u32))
                .collect();
            remaining.sort_unstable();
            for i in remaining {
                self.cells.update(i.to_le_bytes());
            }
        }
    }

    // Adjacent cells belong to one stock region when their confirmed excess
    // touches across a grid edge and the same machining intent applies.
    fn take_region(&mut self, seed: usize, first: ResidualCell, grid: &RegionGrid) -> Region {
        let [width, height] = grid.dimensions;
        let mut fingerprint = Sha256::new();
        fingerprint.update(b"residual-region-v1");
        hash_coordinates(&mut fingerprint, grid.rotation.into_iter().flatten());
        hash_coordinates(&mut fingerprint, grid.pitch);
        let mut region = Region {
            xy: [usize::MAX, usize::MAX, 0, 0],
            z: [f64::INFINITY, f64::NEG_INFINITY],
            depth: 0.,
            cells: 0,
            fingerprint,
        };
        let mut pending = VecDeque::from([(seed, first)]);
        while let Some((index, cell)) = pending.pop_front() {
            let [x, y] = [index % width, index / width];
            let top = cell.actual[0];
            region.include(x, y, cell.target[1], top);
            // Sorted seeds and fixed neighbor order give a stable traversal of
            // this footprint, independent of other regions or hash-map order.
            hash_coordinates(
                &mut region.fingerprint,
                [
                    grid.origin[0] + x as f64 * grid.pitch[0],
                    grid.origin[1] + y as f64 * grid.pitch[1],
                ]
                .into_iter()
                .chain(
                    cell.target
                        .into_iter()
                        .chain(cell.actual)
                        .map(|z| z + grid.origin[2]),
                ),
            );
            let neighbors = [
                index.checked_sub(1).filter(|_| x > 0),
                (x + 1 < width).then_some(index + 1),
                index.checked_sub(width),
                (y + 1 < height).then_some(index + width),
            ];
            for neighbor in neighbors.into_iter().flatten() {
                if let Some(&other) = self.grid.get(&neighbor)
                    && other.deferred_area == cell.deferred_area
                    && other.target[1] <= top + Z_MARGIN_MM
                    && cell.target[1] <= other.actual[0] + Z_MARGIN_MM
                {
                    self.grid.remove(&neighbor);
                    pending.push_back((neighbor, other));
                }
            }
        }
        region
    }

    pub(super) fn append_problems(
        mut self,
        setup: &Value,
        report: &Report,
        stock: &Stock,
        frame: Option<Frame>,
        problems: &mut Vec<Value>,
        intent: &Intent,
        tolerance_mm: f64,
    ) {
        if self.grid.is_empty() {
            return;
        }
        let mut identity = self.cells.clone();
        identity.update(setup.as_str().unwrap_or_default());
        identity.update(&report.stock_sha256);
        identity.update(&report.target_sha256);
        identity.update(tolerance_mm.to_le_bytes());
        let review = format!("{:x}", identity.finalize());
        let mut seeds: Vec<_> = self.grid.keys().copied().collect();
        seeds.sort_unstable();
        let [x, y, _] = stock.spec().min_mm;
        let [dx, dy] = stock.cell_widths_mm();
        let grid = RegionGrid::new(stock, frame);
        let mut findings = Vec::new();
        let mut candidates = HashMap::new();
        for index in seeds {
            let Some(cell) = self.grid.remove(&index) else {
                continue;
            };
            let region = self.take_region(index, cell, &grid);
            add_region(&mut findings, &mut candidates, region, cell.deferred_area);
        }
        for RegionFinding {
            region,
            count,
            area,
        } in findings
        {
            let [x0, y0, x1, y1] = region.xy.map(|i| i as f64);
            let [z0, z1] = region.z;
            let point = [
                x + (x0 + x1) * dx / 2.,
                y + (y0 + y1) * dy / 2.,
                (z0 + z1) / 2.,
            ];
            let size = [(x1 - x0) * dx, (y1 - y0) * dy, z1 - z0];
            let area = area.map(|index| &intent.deferred[index.get() - 1]);
            let description = area.map_or(
                "Unaddressed stock above tolerance. Add a finishing or rest pass for this region",
                |area| area.text.as_str(),
            );
            let owner = area.map_or("", |area| area.owner.as_str());
            let mut message =
                crate::problems::stock_region_message(description, None, point, size, region.depth);
            if count > 1 {
                message.push_str(&format!(" {count} nearby stock patches."));
            }
            let mut finding = crate::problems::problem(
                "left",
                owner,
                None,
                Some(point),
                Some(region.depth),
                &message,
            );
            finding["what"] = json!("material");
            finding["regionDescription"] = json!(description);
            finding["regionSize"] = json!(size.map(|value| (value * 1000.).round() / 1000.));
            finding["residualCells"] = json!(region.cells);
            finding["regionCount"] = json!(count);
            finding["regionFingerprint"] = json!(format!("{:x}", region.fingerprint.finalize()));
            finding["severity"] = json!("warning");
            if let Some(area) = area {
                if area.fix.is_object() {
                    let mut patch = area.fix.clone();
                    patch["setup"] = setup.clone();
                    finding["fix"] = json!({"label":"Add op", "patch":patch});
                }
                finding["feature"] = json!(area.feature);
            }
            if area.is_none_or(|area| area.blocks_post) {
                finding["blocksPost"] = json!(true);
                finding["stockReview"] = json!(review);
            }
            if area.is_some_and(|area| area.blocks_post) {
                finding["finishedSurface"] = json!(true);
            }
            problems.push(finding);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use camlib::material::Assessment;
    use camlib::planar::PlanarRegion;

    fn region_grid(dimensions: [usize; 2]) -> RegionGrid {
        RegionGrid {
            dimensions,
            origin: [0.; 3],
            pitch: [0.25; 2],
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        }
    }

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
    fn stock_regions_join_touching_confirmed_excess_across_the_grid() {
        let intent = Intent::default();
        let mut review = Review::default();
        for (x, y, target, stock) in [
            (0, 0, 0., 1.),
            (0, 1, 0., 1.5),
            (1, 1, 0., 2.),
            (2, 1, 3., 4.), // Adjacent XY with no shared stock height.
            (4, 0, 0., 1.), // No wrap across the row boundary.
        ] {
            let mut finding = cell(x as f64 * 0.25, y as f64 * 0.25, target, stock);
            finding.cell_index = y * 5 + x;
            review.observe(&intent, &finding);
        }
        assert_eq!(review.summary()["unaddressed_definite_cells"], 5);
        let first = review.grid.remove(&0).unwrap();
        let region = review.take_region(0, first, &region_grid([5, 3]));
        assert_eq!(region.cells, 3);
        assert_eq!(region.xy, [0, 0, 2, 2]);
        assert_eq!(region.z, [0., 2.]);
        assert_eq!(region.depth, 2.);
        assert_eq!(review.grid.len(), 2);
    }

    fn measured_region(cells: &[(u32, f64)]) -> Region {
        let grid = region_grid([6, 3]);
        let mut review = Review::default();
        for &(index, height) in cells {
            let mut finding = cell(
                (index % 6) as f64 * 0.25,
                (index / 6) as f64 * 0.25,
                0.,
                height,
            );
            finding.cell_index = index;
            review.observe(&Intent::default(), &finding);
        }
        let seed = *review.grid.keys().min().unwrap();
        let first = review.grid.remove(&seed).unwrap();
        review.take_region(seed, first, &grid)
    }

    #[test]
    fn different_cell_footprints_can_have_identical_region_summaries() {
        let left = measured_region(&[(0, 1.), (1, 1.), (2, 1.), (6, 1.), (12, 1.)]);
        let right = measured_region(&[(0, 1.), (1, 1.), (2, 1.), (8, 1.), (14, 1.)]);
        assert_eq!(left.xy, right.xy);
        assert_eq!(left.z, right.z);
        assert_eq!(left.depth, right.depth);
        assert_eq!(left.cells, right.cells);
        assert_ne!(left.fingerprint.finalize(), right.fingerprint.finalize());
    }

    #[test]
    fn region_evidence_changes_only_when_its_cells_change() {
        let original = measured_region(&[(0, 1.), (1, 1.), (5, 1.)]);
        let other_region_edited = measured_region(&[(5, 2.), (1, 1.), (0, 1.)]);
        let region_edited = measured_region(&[(0, 1.), (1, 0.75), (5, 1.)]);
        assert_eq!(original.xy, region_edited.xy);
        assert_eq!(original.z, region_edited.z);
        assert_eq!(original.depth, region_edited.depth);
        assert_eq!(original.cells, region_edited.cells);
        let original = original.fingerprint.finalize();
        assert_eq!(original, other_region_edited.fingerprint.finalize());
        assert_ne!(original, region_edited.fingerprint.finalize());
    }

    #[test]
    fn similar_thin_patches_share_one_finding_per_feature_and_height() {
        let mut findings = Vec::new();
        let mut candidates = HashMap::new();
        let feature = NonZeroUsize::new(1);
        add_region(
            &mut findings,
            &mut candidates,
            measured_region(&[(0, 0.28)]),
            feature,
        );
        let mut lower_patch = measured_region(&[(5, 0.35)]);
        lower_patch.z = lower_patch.z.map(|z| z - 0.5);
        add_region(&mut findings, &mut candidates, lower_patch, feature);
        add_region(
            &mut findings,
            &mut candidates,
            measured_region(&[(4, 0.32)]),
            NonZeroUsize::new(2),
        );
        add_region(
            &mut findings,
            &mut candidates,
            measured_region(&[(10, 1.25)]),
            feature,
        );
        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0].count, 2);
        assert_eq!(findings[0].region.cells, 2);
        assert_eq!(findings[0].region.depth, 0.35);
    }

    #[test]
    fn flipped_stock_credits_only_margin_cleared_over_the_entire_cell() {
        let stock = Stock::new(camlib::stock::StockSpec {
            version: 1,
            units: "mm".into(),
            min_mm: [0.; 3],
            max_mm: [4., 2., 2.],
            cell_size_mm: 1.,
            max_cells: 16,
        })
        .unwrap();
        let current = Frame {
            origin: [0.; 3],
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        };
        let flipped = Frame {
            origin: [4., 0., 2.],
            rotation: [[-1., 0., 0.], [0., 1., 0.], [0., 0., -1.]],
        };
        let mut snapshot = stock.snapshot();
        for (index, cell) in snapshot.cells.iter_mut().enumerate() {
            if index % 4 >= 2 {
                cell.lower_mm = 0.;
                cell.upper_mm = 0.;
            }
        }
        let cut = Stock::from_snapshot(snapshot).unwrap();
        let mut review = Review::default();
        for (index, target) in [(0, 0.), (1, 0.), (2, 0.), (4, 1.)] {
            let mut finding = cell((index % 4) as f64, (index / 4) as f64, target, 2.);
            finding.cell_index = index;
            review.observe(&Intent::default(), &finding);
        }
        review.exclude_cleared_margin(
            &stock,
            &[OppositeStock::new(current, flipped, &stock).unwrap()],
        );
        assert_eq!(review.unexplained, 4);
        review.exclude_cleared_margin(
            &stock,
            &[OppositeStock::new(current, flipped, &cut).unwrap()],
        );
        assert_eq!(review.opposing_setup, 1);
        assert_eq!(review.unexplained, 3);
        assert!(!review.grid.contains_key(&0));
        assert!(review.grid.contains_key(&1)); // touches an uncleared cell
        assert!(review.grid.contains_key(&2)); // outside the cut
        assert!(review.grid.contains_key(&4)); // within the part
        assert!(OppositeStock::new(current, current, &cut).is_none());
    }
}
