//! Part-frame inputs shared by job planning and program lowering.

use std::sync::OnceLock;

use chipwise_cutter::Assembly;
use chipwise_geom::{
    Aabb3, Chart, FaceId, FaceInfo, MeshBuildOptions, Part as PartFrame, Point3, PointIn, Rigid,
    SurfaceHint, TriMesh, Unit3, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{MachineModel, Setup, TableFitError, TableSeat, check_table_fit};
use chipwise_stockview::{AnalyticStock, StockBlank};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::spec::params::SettingSource;
use crate::{Bounds, Job, Operation, Part, chain::FixtureMesh, plan};

pub struct ProgramGeometry {
    pub part: TriMesh,
    /// Authored blank for independent lowering and replay. The planner
    /// supplies its per-operation stock separately.
    pub stock: AnalyticStock,
    /// The shape `stock` was made from, with `tolerance.total()`.
    pub blank: StockBlank,
    pub machine: MachineModel,
    pub tolerance: ToleranceBudget,
}

impl ProgramGeometry {
    /// The loaded machine and cycle policy used for this job's lowering.
    pub fn machine(job: &Job) -> Result<MachineModel, String> {
        let catalog = job.machine_definition()?;
        let mut machine = crate::catalogs::job_machine_model(job)?;
        let canned_cycles = catalog
            .additional_fields
            .get("canned_cycles")
            .and_then(|value| value.as_bool());
        machine.set_cycle_options(job.rigid_tapping(), canned_cycles);
        Ok(machine)
    }

    pub fn new(part: &Part, job: &Job) -> Result<Self, String> {
        Self::with_mesh(part, job, || mesh_from_step(part, super::uses_swarf(job)))
    }

    pub(super) fn with_mesh(
        part: &Part,
        job: &Job,
        mesh: impl FnOnce() -> Result<TriMesh, String>,
    ) -> Result<Self, String> {
        let tolerance = ToleranceBudget::finishing()
            .scaled_to(job.finish_tolerance_mm)
            .map_err(|e| e.to_string())?;
        let Bounds { min, max } = job.stock.bounds(part.bbox)?;
        let blank = match job.stock.bar(part.bbox)? {
            Some(bar) => StockBlank::Cylinder {
                start: Point3::from_array(bar.start),
                end: Point3::from_array(bar.end),
                radius: bar.radius,
            },
            None => StockBlank::Box(Aabb3 {
                min: Point3::from_array(min),
                max: Point3::from_array(max),
            }),
        };
        let stock = AnalyticStock::new(blank, tolerance.total()).map_err(|e| e.to_string())?;
        let machine = Self::machine(job)?;
        Ok(Self {
            part: mesh()?,
            stock,
            blank,
            machine,
            tolerance,
        })
    }
}

pub(crate) fn machine_model(definition: &chipwise_tools::Machine) -> Result<MachineModel, String> {
    if definition.tcp.is_some() {
        return MachineModel::from_machine(definition).map_err(|error| error.to_string());
    }
    // Feeds-only and offline rotary profiles retain the existing XYZ
    // lowering defaults. These profiles supply no machine collision model.
    static FALLBACK: OnceLock<Result<MachineModel, String>> = OnceLock::new();
    let fallback = FALLBACK
        .get_or_init(|| {
            let mut source = chipwise_kinematics::profiles::named("xyz")
                .map_err(|error| error.to_string())?
                .machine()
                .clone();
            source.additional_fields.remove("table_linear");
            source.additional_fields.remove("bodies");
            source.additional_fields.remove("body_collision_exclusions");
            MachineModel::from_machine(&source).map_err(|error| error.to_string())
        })
        .clone()?;
    // The stand-in supplies missing motion data. Its rapid ceiling cannot
    // make a catalog machine faster. Use the same limit for choosing links,
    // lowering G0 and estimating the posted program.
    let rapid = match (
        definition.max_rapid_mm_min,
        fallback.machine().max_rapid_mm_min,
    ) {
        (Some(requested), Some(limit)) => Some(requested.min(limit)),
        (a, b) => a.or(b),
    };
    if fallback.machine().controller_blend == definition.controller_blend
        && fallback.machine().max_rapid_mm_min == rapid
    {
        return Ok(fallback);
    }
    let mut source = fallback.machine().clone();
    source.controller_blend = definition.controller_blend;
    source.max_rapid_mm_min = rapid;
    MachineModel::from_machine(&source).map_err(|error| error.to_string())
}

#[cfg(test)]
mod fallback_tests {
    use super::*;

    #[test]
    fn an_xyz_substitute_keeps_the_slower_rapid_limit_without_leaking_between_jobs() {
        let mut catalog = chipwise_kinematics::profiles::named("xyz")
            .unwrap()
            .machine()
            .clone();
        catalog.tcp = None;
        catalog.max_rapid_mm_min = None;
        let original = machine_model(&catalog).unwrap();
        let ceiling = original.machine().max_rapid_mm_min.unwrap();
        for (limit, expected) in [
            (Some(ceiling / 3.), ceiling / 3.),
            (Some(ceiling * 1.5), ceiling),
            (None, ceiling),
        ] {
            catalog.max_rapid_mm_min = limit;
            let model = machine_model(&catalog).unwrap();
            assert_eq!(model.machine().max_rapid_mm_min, Some(expected));
            assert_eq!(
                model.machine().max_jerk_mm_s3,
                original.machine().max_jerk_mm_s3
            );
            assert_eq!(model.linear(), original.linear());
        }
    }
}

pub fn setup_mount(setup: &Value) -> Result<Setup, String> {
    let rows: [[f64; 3]; 3] = read(&setup["rotation"], "setup rotation")?;
    let [x, y, z] = rows;
    let shift = plan::setup_transform(setup)?([0.; 3]);
    Ok(Setup {
        work_from_part: [
            x[0], x[1], x[2], shift[0], y[0], y[1], y[2], shift[1], z[0], z[1], z[2], shift[2], 0.,
            0., 0., 1.,
        ],
        ..Setup::default()
    })
}

/// Stock and workholding bounds of a resolved setup, in work coordinates.
/// A vise's base below the stock is part of it: the vise stands on the
/// table, not the stock.
pub fn work_envelope(setup: &Value) -> Result<Aabb3, String> {
    let Bounds { min, max } = read::<Bounds>(&setup["stock"], "setup stock")?;
    let mut envelope = Aabb3 {
        min: Point3::from_array(min),
        max: Point3::from_array(max),
    };
    if let Some(base) = vise_base(setup)? {
        envelope.min = envelope.min.min(base.min);
        envelope.max = envelope.max.max(base.max);
    }
    for item in setup["fixtures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| !crate::fixtures::drawn_only(item))
    {
        let Bounds { min, max } = read::<Bounds>(item, "fixture bounds")?;
        envelope.min = envelope.min.min(Point3::from_array(min));
        envelope.max = envelope.max.max(Point3::from_array(max));
    }
    Ok(envelope)
}

/// Seat the setup's stock and workholding on the machine's table bodies.
/// `None` when the profile models no table rotary bodies.
pub fn table_fit(
    machine: &MachineModel,
    setup: &Value,
) -> Result<Option<Result<TableSeat, TableFitError>>, String> {
    Ok(check_table_fit(machine, work_envelope(setup)?))
}

/// Planning chart at the resolved operation origin and axes.
pub(crate) fn operation_frame(setup: &Value) -> Result<(Rigid<Chart, PartFrame>, Unit3), String> {
    let rows = read(&setup["rotation"], "setup rotation")?;
    let origin = Point3::from_array(read(&setup["origin_model"], "setup origin")?);
    setup_frame(origin, rows)
}

fn setup_frame(
    origin: Point3,
    rows: [[f64; 3]; 3],
) -> Result<(Rigid<Chart, PartFrame>, Unit3), String> {
    let [Some(x), Some(y), Some(z)] = rows.map(|row| Unit3::new(Point3::from_array(row))) else {
        return Err("Invalid operation frame axes".into());
    };
    let frame = Rigid::from_axes(origin, x, y, 1e-9).map_err(|error| error.to_string())?;
    Ok((frame, z))
}

pub fn import_library(library: &Value) -> Result<chipwise_tools::Library, String> {
    chipwise_tools::import_default(&library.to_string(), None)
        .map(|imported| imported.library)
        .map_err(|e| e.to_string())
}

pub fn tool_definition(
    library: &chipwise_tools::Library,
    operation: &Operation,
    id: &str,
) -> Result<chipwise_tools::Tool, String> {
    tool_with_stickout(
        library,
        operation.calculated.as_ref().unwrap_or(&Value::Null),
        id,
    )
}

/// The catalog tool `id` at the stickout the operation's cutting data
/// records for it.
pub(crate) fn tool_with_stickout<'a>(
    library: &chipwise_tools::Library,
    calculated: impl SettingSource<'a>,
    id: &str,
) -> Result<chipwise_tools::Tool, String> {
    let mut tool = library
        .tools
        .iter()
        .find(|tool| tool.id == id)
        .ok_or_else(|| format!("Tool {id} is outside the effective catalog"))?
        .clone();
    if calculated.setting("tool").is_some_and(|tool| tool == id) {
        tool.stickout = calculated
            .setting("stickout_mm")
            .and_then(Value::as_f64)
            .or(tool.stickout);
    }
    Ok(tool)
}

pub fn assembly(
    library: &chipwise_tools::Library,
    tool: &chipwise_tools::Tool,
) -> Result<Assembly, String> {
    Assembly::from_tool(tool, library.holder_for(tool))
        .map(|mapped| mapped.assembly)
        .map_err(|e| format!("Tool {}: {e}", tool.id))
}

/// Map the catalog assembly with an optional spindle envelope from the selected machine.
pub fn assembly_for_machine(
    library: &chipwise_tools::Library,
    tool: &chipwise_tools::Tool,
    machine: &chipwise_kinematics::MachineModel,
) -> Result<Assembly, String> {
    let Some(nose) = machine.machine().additional_fields.get("spindle_nose") else {
        return assembly(library, tool);
    };
    let nose = serde_json::to_value(nose)
        .and_then(serde_json::from_value)
        .map_err(|error| format!("Invalid machine spindle_nose: {error}"))?;
    Assembly::from_tool_with_spindle(tool, library.holder_for(tool), Some(nose))
        .map(|mapped| mapped.assembly)
        .map_err(|error| format!("Tool {}: {error}", tool.id))
}

pub struct ResolvedFixture {
    pub name: String,
    pub mesh: TriMesh,
    /// The operations this fixture is in place for; `None` for every one.
    pub operations: Option<Vec<String>>,
    /// Distance in mm every part of the tool keeps from this fixture.
    pub clearance_mm: f64,
}

impl ResolvedFixture {
    /// Whether the fixture is in place while this operation runs.
    pub fn applies_to(&self, operation: &str) -> bool {
        self.operations
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == operation))
    }

    pub fn as_mesh(&self) -> FixtureMesh<'_> {
        FixtureMesh {
            name: &self.name,
            mesh: &self.mesh,
            clearance_mm: self.clearance_mm,
        }
    }
}

/// The vise base below the verified gap, across the stock footprint and as
/// deep as the stock is thick, in work coordinates. `None` without a vise.
fn vise_base(setup: &Value) -> Result<Option<Aabb3>, String> {
    let Some(gap) = setup["vise"]["underStockClearance"].as_f64() else {
        return Ok(None);
    };
    let stock = crate::fixtures::held_stock(setup)?;
    let floor = stock.min[2] - gap;
    let [xmin, ymin, bottom] = stock.min;
    let [xmax, ymax, top] = stock.max;
    Ok(Some(Aabb3 {
        min: Point3::new(xmin, ymin, floor - (top - bottom).max(1.0)),
        max: Point3::new(xmax, ymax, floor),
    }))
}

/// Bound the vise base below the verified gap, across the stock footprint.
pub(super) fn vise_support(setup: &Value) -> Result<Option<ResolvedFixture>, String> {
    let Some(base) = vise_base(setup)? else {
        return Ok(None);
    };
    let (frame, _) = operation_frame(setup)?;
    let to_part = |point: Point3| frame.apply_point(PointIn::new(point)).into_inner();
    let a = to_part(base.min);
    // A cut may come down to the top of this support, as to any other.
    let b = to_part(Point3::new(
        base.max.x,
        base.max.y,
        base.max.z - SUPPORT_CONTACT_MM,
    ));
    Ok(Some(ResolvedFixture {
        name: "Vise base below stock".into(),
        mesh: box_mesh(a.min(b), a.max(b))?,
        operations: None,
        // This box already stands for the vise's own gap under the stock.
        clearance_mm: 0.0,
    }))
}

/// Selected bodies are already in the part frame. Workholding boxes
/// and vise jaws are transformed into that frame before meshing.
pub fn fixture_meshes(setup: &Value, operations: &[&str]) -> Result<Vec<ResolvedFixture>, String> {
    collect_fixture_meshes(setup, |item| {
        operations
            .iter()
            .any(|op| crate::fixtures::applies_to(item, op))
    })
}

/// Workholding and blocks the user authored for the setup that apply to
/// this operation, meshed in the part frame. Automatic vises and parallels
/// are excluded: strategies plan with those through the clearance scene.
pub(crate) fn keep_out_meshes(
    setup: &Value,
    operation: &str,
) -> Result<Vec<ResolvedFixture>, String> {
    collect_fixture_meshes(setup, |item| is_keep_out(item, operation))
}

/// The authored keep-outs that apply to `operation` and the rotary chuck
/// and tailstock holding the setup's bar, meshed in the part frame: what a
/// clearing planner keeps its tool off as it lays out its passes. The chuck
/// is no keep-out that transfers rise over, but a planner that does not
/// know of it lays passes into its jaws that the checks then refuse.
pub(crate) fn planned_around_meshes(
    setup: &Value,
    operation: &str,
) -> Result<Vec<ResolvedFixture>, String> {
    collect_fixture_meshes(setup, |item| {
        is_keep_out(item, operation) || item["source"] == "chuck"
    })
}

/// Whether a setup fixture is an authored keep-out that applies to `operation`.
pub(crate) fn is_keep_out(item: &Value, operation: &str) -> bool {
    item["source"] == "job"
        && item["kind"] != "vise"
        && crate::fixtures::applies_to(item, operation)
}

/// How far below its real top a support under the stock is modelled, in mm,
/// so a tool that comes down to that top is clear of it.
const SUPPORT_CONTACT_MM: f64 = 0.05;

pub(crate) fn collect_fixture_meshes(
    setup: &Value,
    include: impl Fn(&Value) -> bool,
) -> Result<Vec<ResolvedFixture>, String> {
    let mount = setup_mount(setup)?;
    let origin: [f64; 3] = read(&setup["origin_model"], "setup origin")?;
    let rotation = mount.work_from_part;
    let to_part = |p: [f64; 3]| {
        Point3::from_array(std::array::from_fn(|i| {
            origin[i] + (0..3).map(|j| rotation[4 * j + i] * p[j]).sum::<f64>()
        }))
    };
    // The setup's margin from its fixtures (#154). The posted-program
    // replay requires the same margin, so a move planned without it would
    // be rejected there.
    let clearance_mm = setup["fixture_clearance_mm"]
        .as_f64()
        .filter(|clearance| clearance.is_finite())
        .map_or(0.0, |clearance| clearance.max(0.0));
    // The underside of the stock the setup starts from, which a support
    // such as a fixture plate carries.
    let seat = crate::fixtures::held_stock(setup)
        .ok()
        .or_else(|| serde_json::from_value::<Bounds>(setup["stock"].clone()).ok())
        .map(|stock| stock.min[2]);
    setup["fixtures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| !crate::fixtures::drawn_only(item) && include(item))
        .map(|item| {
            let name = read(&item["id"], "fixture ID")?;
            let Bounds { min, mut max } =
                read::<Bounds>(item, "fixture bounds")?.validate("fixture")?;
            // A cut through the stock ends on the top of what the stock
            // rests on. That touch is contact with a support, not a
            // collision, so the support's top stands just below the seat.
            // A cut that goes deeper still runs into it.
            if seat.is_some_and(|seat| max[2] <= seat + 1e-9)
                && max[2] - min[2] > 2.0 * SUPPORT_CONTACT_MM
            {
                max[2] -= SUPPORT_CONTACT_MM;
            }
            let a = to_part(min);
            let b = to_part(max);
            let mesh = if item["kind"] == "mesh" {
                read::<crate::bodies::BodyMesh>(&item["mesh_model"], "fixture body")?.solid()?
            } else if let Some(centre) = item.get("liveCentre") {
                let centre: crate::fixtures::LiveCentre = read(centre, "live centre")?;
                let (vertices, triangles) = centre.mesh();
                let ids = vec![FaceId(0); triangles.len()];
                let info = vec![FaceInfo {
                    id: FaceId(0),
                    hint: SurfaceHint::Freeform,
                }];
                TriMesh::new(
                    vertices.into_iter().map(to_part).collect(),
                    triangles,
                    ids,
                    info,
                    MeshBuildOptions::default(),
                )
                .map_err(|error| error.to_string())?
            } else {
                box_mesh(a.min(b), a.max(b))?
            };
            Ok(ResolvedFixture {
                name,
                mesh,
                operations: (item["appliesTo"] != "all").then(|| {
                    item["appliesTo"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|id| id.as_str().map(str::to_owned))
                        .collect()
                }),
                clearance_mm,
            })
        })
        .collect()
}

/// A closed box mesh between two corners.
pub fn box_mesh(min: Point3, max: Point3) -> Result<TriMesh, String> {
    let [x0, y0, z0] = min.to_array();
    let [x1, y1, z1] = max.to_array();
    let vertices = vec![
        Point3::new(x0, y0, z0),
        Point3::new(x1, y0, z0),
        Point3::new(x1, y1, z0),
        Point3::new(x0, y1, z0),
        Point3::new(x0, y0, z1),
        Point3::new(x1, y0, z1),
        Point3::new(x1, y1, z1),
        Point3::new(x0, y1, z1),
    ];
    let faces = [
        [3, 2, 1, 0],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let triangles = faces
        .into_iter()
        .flat_map(|[a, b, c, d]| [[a, b, c], [a, c, d]])
        .collect();
    let face_of = (0..6).flat_map(|id| [FaceId(id); 2]).collect();
    let info = (0..6)
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        info,
        MeshBuildOptions::default(),
    )
    .map_err(|e| e.to_string())
}

fn read<T: DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    T::deserialize(value).map_err(|error| format!("{label}: {error}"))
}

pub fn part_mesh(part: &Part) -> Result<TriMesh, String> {
    mesh_from_step(part, false)
}

pub(super) fn mesh_from_step(part: &Part, swarf: bool) -> Result<TriMesh, String> {
    if let Some(model) = &part.model {
        return model.prepared_mesh(swarf);
    }
    let positions: Vec<f64> = read(&part.mesh["positions"], "STEP mesh positions")?;
    let indices: Vec<u32> = read(&part.mesh["indices"], "STEP mesh indices")?;
    let faces: Vec<[usize; 2]> = read(&part.mesh["faces"], "STEP mesh face ranges")?;
    let (positions, trailing_positions) = positions.as_chunks::<3>();
    let (triangles, trailing_indices) = indices.as_chunks::<3>();
    if !trailing_positions.is_empty() || !trailing_indices.is_empty() {
        return Err("Invalid STEP mesh".into());
    }
    let vertices: Vec<_> = positions.iter().copied().map(Point3::from_array).collect();
    let triangles = triangles.to_vec();
    let mut face_of = vec![None; triangles.len()];
    let mut info = Vec::new();
    let step_faces = part.analysis["faces"].as_array();
    for (index, [start, count]) in faces.into_iter().enumerate() {
        let id = FaceId(u32::try_from(index).map_err(|_| "Too many STEP mesh faces")?);
        let range = start
            .checked_add(count)
            .ok_or("Invalid STEP mesh face range")?;
        face_of
            .get_mut(start..range)
            .ok_or("STEP mesh face range is out of bounds")?
            .fill(Some(id));
        let hint = if swarf {
            step_faces
                .and_then(|faces| faces.get(index))
                .filter(|face| face["id"].as_u64() == Some(u64::from(id.0)))
                .and_then(|face| {
                    let points = triangles[start..range]
                        .iter()
                        .flatten()
                        .filter_map(|&i| vertices.get(i as usize).copied());
                    ruled_hint(face, points)
                })
                .unwrap_or(SurfaceHint::Freeform)
        } else {
            SurfaceHint::Freeform
        };
        info.push(FaceInfo { id, hint });
    }
    let face_of = face_of
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("STEP mesh triangles are missing source faces")?;
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        info,
        MeshBuildOptions {
            drop_degenerate: true,
            weld_tolerance_mm: Some(0.0),
        },
    )
    .map_err(|error| error.to_string())
}

fn ruled_hint(face: &Value, points: impl Iterator<Item = Point3>) -> Option<SurfaceHint> {
    let point = |key| {
        read::<[f64; 3]>(&face[key], key)
            .ok()
            .map(Point3::from_array)
            .filter(|point| point.is_finite())
    };
    let axis = Unit3::new(point("direction")?)?;
    match face["kind"].as_str()? {
        "plane" => Some(SurfaceHint::Plane {
            normal: axis,
            offset_mm: point("centroid")?.dot(axis.get()),
        }),
        "cylinder" => Some(SurfaceHint::Cylinder {
            axis_point: point("origin")?,
            axis,
            radius_mm: face["radius"].as_f64().filter(|&radius| radius > 0.0)?,
        }),
        "cone" => cone_hint(point("origin")?, axis, points),
        _ => None,
    }
}

pub(crate) fn cone_hint(
    axis_point: Point3,
    axis: Unit3,
    points: impl Iterator<Item = Point3>,
) -> Option<SurfaceHint> {
    // STEP analysis retains the cone axis. Its mesh vertices lie on the
    // source cone, so two separated axial stations recover its opening.
    let (mut low, mut high) = ([f64::INFINITY, 0.0], [f64::NEG_INFINITY, 0.0]);
    for point in points {
        let relative = point - axis_point;
        let axial = relative.dot(axis.get());
        let radial = (relative - axial * axis.get()).length();
        if axial < low[0] {
            low = [axial, radial];
        }
        if axial > high[0] {
            high = [axial, radial];
        }
    }
    if high[0] - low[0] < 1e-6 {
        return None;
    }
    let slope = (high[1] - low[1]) / (high[0] - low[0]);
    if slope.abs() < 1e-8 || !slope.is_finite() {
        return None;
    }
    let apex = axis_point + (low[0] - low[1] / slope) * axis.get();
    let half_angle = slope.abs().atan();
    (apex.is_finite() && half_angle < std::f64::consts::FRAC_PI_2).then_some(SurfaceHint::Cone {
        apex,
        axis: if slope > 0.0 { axis } else { -axis },
        half_angle,
    })
}
