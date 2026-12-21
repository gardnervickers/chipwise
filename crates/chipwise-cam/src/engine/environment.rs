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
        Self::with_mesh(part, job, |tolerance| {
            if part.step_source().is_some()
                && job
                    .operations
                    .iter()
                    .any(|op| op.enabled && op.kind == super::spec::OpKind::EdgeChamfer)
            {
                super::chamfer::clearance_mesh(part, tolerance).map(|mesh| (*mesh).clone())
            } else {
                mesh_from_step(part, super::uses_swarf(job))
            }
        })
    }

    pub(super) fn with_mesh(
        part: &Part,
        job: &Job,
        mesh: impl FnOnce(ToleranceBudget) -> Result<TriMesh, String>,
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
            part: mesh(tolerance)?,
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
    let shift = plan::setup_transform(setup)?([0.; 3]);
    Ok(mount_from_rows(rows, shift))
}

pub(crate) fn mount_from_rows([x, y, z]: [[f64; 3]; 3], shift: [f64; 3]) -> Setup {
    Setup {
        work_from_part: [
            x[0], x[1], x[2], shift[0], y[0], y[1], y[2], shift[1], z[0], z[1], z[2], shift[2], 0.,
            0., 0., 1.,
        ],
        ..Setup::default()
    }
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
    /// Include this geometry when sizing the full automatic retract.
    pub retract_over: bool,
    /// Physical geometry when `mesh` has numerical relief for support contact.
    pub support: Option<Box<ContactSupport>>,
    /// The operations this fixture is in place for; `None` for every one.
    pub operations: Option<Vec<String>>,
    /// Distance in mm every part of the tool keeps from this fixture.
    pub clearance_mm: f64,
}

/// The unrelieved surface of a support. The plane is in setup work Z,
/// while both fixture meshes are in the part frame.
#[derive(serde::Serialize)]
pub struct ContactSupport {
    top: f64,
    pub mesh: TriMesh,
}

impl ContactSupport {
    /// Whether a lower bound on tool height rules out contact relief.
    pub fn crossed(&self, floor: f64) -> bool {
        crosses_plane(self.top, floor)
    }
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
            retract_over: self.retract_over,
        }
    }
}

/// The vise base below the verified gap, across the stock footprint and as
/// deep as the stock is thick, in work coordinates. `None` without a vise.
pub(crate) fn vise_base(setup: &Value) -> Result<Option<Aabb3>, String> {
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
fn vise_support(setup: &Value, floor: f64) -> Result<Option<ResolvedFixture>, String> {
    let Some(base) = vise_base(setup)? else {
        return Ok(None);
    };
    let (frame, _) = operation_frame(setup)?;
    let to_part = |point: Point3| frame.apply_point(PointIn::new(point)).into_inner();
    let (mesh, support) = support_box(base.min, base.max, floor, to_part)?;
    Ok(Some(ResolvedFixture {
        name: VISE_BASE.into(),
        mesh,
        retract_over: false,
        support,
        operations: None,
        // This box already stands for the vise's own gap under the stock.
        clearance_mm: 0.0,
    }))
}

/// Selected bodies are already in the part frame. Workholding boxes
/// and vise jaws are transformed into that frame before meshing.
pub fn fixture_meshes(setup: &Value, operations: &[&str]) -> Result<Vec<ResolvedFixture>, String> {
    fixtures_for_reach(setup, operations, f64::INFINITY)
}

pub(super) const VISE_BASE: &str = "Vise base below stock";

pub(super) fn fixtures_for_reach(
    setup: &Value,
    operations: &[&str],
    floor: f64,
) -> Result<Vec<ResolvedFixture>, String> {
    let mut fixtures = collect_for_reach(setup, floor, |item| {
        operations
            .iter()
            .any(|op| crate::fixtures::applies_to(item, op))
    })?;
    fixtures.extend(vise_support(setup, floor)?);
    Ok(fixtures)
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
    authored_keep_out(item) && crate::fixtures::applies_to(item, operation)
}

fn authored_keep_out(item: &Value) -> bool {
    item["source"] == "job" && item["kind"] != "vise"
}

/// How far below its real top a support under the stock is modelled, in mm,
/// so a tool that comes down to that top is clear of it.
const SUPPORT_CONTACT_MM: f64 = 0.05;

pub(crate) fn collect_fixture_meshes(
    setup: &Value,
    include: impl Fn(&Value) -> bool,
) -> Result<Vec<ResolvedFixture>, String> {
    collect_for_reach(setup, f64::INFINITY, include)
}

// The clearance solver needs separation at an allowed touch, but this
// numerical relief must never authorize cutting into a support.
fn crosses_plane(top: f64, floor: f64) -> bool {
    floor < top - 1e-9
}

fn support_box(
    min: Point3,
    max: Point3,
    floor: f64,
    to_part: impl Fn(Point3) -> Point3,
) -> Result<(TriMesh, Option<Box<ContactSupport>>), String> {
    let mesh = mapped_box_mesh(min, max, &to_part)?;
    let top = max.z;
    if crosses_plane(top, floor) {
        return Ok((mesh, None));
    }
    let relieved = Point3::new(max.x, max.y, top - SUPPORT_CONTACT_MM);
    Ok((
        mapped_box_mesh(min, relieved, to_part)?,
        Some(Box::new(ContactSupport { top, mesh })),
    ))
}

fn support_seat(setup: &Value) -> Option<f64> {
    // A specified clearance excludes contact even at the seat.
    if setup["fixture_clearance_mm"]
        .as_f64()
        .is_some_and(|mm| mm > 0.)
    {
        return None;
    }
    crate::fixtures::held_stock(setup)
        .ok()
        .or_else(|| serde_json::from_value::<Bounds>(setup["stock"].clone()).ok())
        .map(|stock| stock.min[2])
}

fn support_plane(item: &Value, seat: Option<f64>) -> Option<f64> {
    let top = item["max"][2].as_f64()?;
    (top <= seat? + 1e-9
        && top - item["min"][2].as_f64()? > 2. * SUPPORT_CONTACT_MM
        && item["kind"] != "mesh"
        && item.get("liveCentre").is_none())
    .then_some(top)
}

/// Highest surface for which the clearance solver still has contact
/// relief. A completed toolpath descending past it needs a fresh proof
/// against all the crossed surfaces at their physical heights.
pub(super) fn relieved_support(
    setup: &Value,
    operation: &str,
    floor: f64,
) -> Result<Option<f64>, String> {
    let seat = support_seat(setup);
    let boxes = setup["fixtures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| {
            !crate::fixtures::drawn_only(item) && crate::fixtures::applies_to(item, operation)
        })
        .filter_map(|item| support_plane(item, seat));
    Ok(boxes
        .chain(vise_base(setup)?.map(|base| base.max.z))
        .filter(|&top| !crosses_plane(top, floor))
        .reduce(f64::max))
}

/// Programmed tips include the bottoms of drill cycles and the extrema
/// of arcs and helices. Only for an upright cutter is the tip necessarily
/// the lowest point of the tool. Otherwise use full supports throughout.
pub(super) fn swept_floor(
    setup: &Value,
    path: &chipwise_toolpath::Toolpath,
) -> Result<f64, String> {
    use chipwise_toolpath::Span;
    let (_, up) = operation_frame(setup)?;
    let upright = path.spans.iter().all(|span| match span {
        Span::ConstantAxis { axis, .. } | Span::Cycle { axis, .. } | Span::Spline { axis, .. } => {
            *axis == up
        }
        Span::Reposition { from, to, .. } => from.axis == up && to.axis == up,
        Span::Simultaneous { .. } => false,
        Span::Event(_) => true,
    });
    if !upright {
        return Ok(f64::NEG_INFINITY);
    }
    let bounds = path.bounds();
    let tips = Bounds {
        min: bounds.min.to_array(),
        max: bounds.max.to_array(),
    };
    Ok(plan::stock_bounds(tips, setup, false)
        .map(|b| b.min[2])
        .filter(|z| z.is_finite())
        .unwrap_or(f64::NEG_INFINITY))
}

fn collect_for_reach(
    setup: &Value,
    floor: f64,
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
    let seat = support_seat(setup);
    setup["fixtures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| !crate::fixtures::drawn_only(item) && include(item))
        .map(|item| {
            let name = read(&item["id"], "fixture ID")?;
            let Bounds { min, max } =
                read::<Bounds>(item, "fixture bounds")?.validate("fixture")?;
            let box_point = |point: Point3| to_part(point.to_array());
            let (mesh, support) = if support_plane(item, seat).is_some() {
                support_box(min.into(), max.into(), floor, box_point)?
            } else if item["kind"] == "mesh" {
                let body = read::<crate::bodies::BodyMesh>(&item["mesh_model"], "fixture body")?;
                (body.solid()?, None)
            } else if let Some(centre) = item.get("liveCentre") {
                let centre: crate::fixtures::LiveCentre = read(centre, "live centre")?;
                let (vertices, triangles) = centre.mesh();
                let ids = vec![FaceId(0); triangles.len()];
                let info = vec![FaceInfo {
                    id: FaceId(0),
                    hint: SurfaceHint::Freeform,
                }];
                let mesh = TriMesh::new(
                    vertices.into_iter().map(to_part).collect(),
                    triangles,
                    ids,
                    info,
                    MeshBuildOptions::default(),
                )
                .map_err(|error| error.to_string())?;
                (mesh, None)
            } else {
                (mapped_box_mesh(min.into(), max.into(), box_point)?, None)
            };
            Ok(ResolvedFixture {
                name,
                mesh,
                retract_over: authored_keep_out(item),
                support,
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
    mapped_box_mesh(min, max, std::convert::identity)
}

/// Transform the solid, including all eight corners. Opposite corners
/// alone cannot describe a box turned relative to the model axes.
fn mapped_box_mesh(
    min: Point3,
    max: Point3,
    to_part: impl Fn(Point3) -> Point3,
) -> Result<TriMesh, String> {
    let [x0, y0, z0] = min.to_array();
    let [x1, y1, z1] = max.to_array();
    let vertices = [
        Point3::new(x0, y0, z0),
        Point3::new(x1, y0, z0),
        Point3::new(x1, y1, z0),
        Point3::new(x0, y1, z0),
        Point3::new(x0, y0, z1),
        Point3::new(x1, y0, z1),
        Point3::new(x1, y1, z1),
        Point3::new(x0, y1, z1),
    ]
    .map(to_part)
    .to_vec();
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

#[cfg(test)]
mod support_tests {
    use super::*;
    use chipwise_toolpath::{CycleKind, Feed, HoleCycle, HoleTarget, OpId, Span, ToolId, Toolpath};
    use serde_json::json;

    #[test]
    fn a_support_yawed_45_degrees_keeps_its_eight_physical_corners() {
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let setup = json!({
            "origin_model":[8.,5.,7.],
            "rotation":[[c,c,0.],[-c,c,0.],[0.,0.,1.]],
            "incoming_stock":{"min":[-4.,-4.,-2.],"max":[4.,4.,3.]},
            "fixtures":[{"id":"plate","kind":"box","min":[-1.,-1.,-5.],
                "max":[1.,1.,-2.],"appliesTo":"all"}]
        });
        let fixtures = fixtures_for_reach(&setup, &["op"], -2.02).unwrap();
        let mesh = &fixtures[0].mesh;
        for z in [2., 5.] {
            for (x, y) in [(-2. * c, 0.), (2. * c, 0.), (0., -2. * c), (0., 2. * c)] {
                let corner = Point3::new(8. + x, 5. + y, z);
                assert!(
                    mesh.vertices().iter().any(|v| v.distance(corner) < 1e-9),
                    "{corner:?}"
                );
            }
        }
    }

    #[test]
    fn drilling_in_a_turned_setup_restores_each_support_the_tip_can_enter() {
        // Work Z is part X. The point reaches X=9.98, crossing the
        // X=10 seat while just touching the second support.
        let plate = |id: &str, top: f64, y: f64| {
            json!({
                "id":id,"kind":"box","min":[0.,y,-13.],"max":[10.,y+2.,top],"appliesTo":"all"
            })
        };
        let setup = json!({
            "origin_model":[20.,0.,0.],
            "rotation":[[0.,1.,0.],[0.,0.,1.],[1.,0.,0.]],
            "incoming_stock":{"min":[0.,0.,-10.],"max":[10.,10.,0.]},
            "fixtures":[plate("left",-10.,0.),plate("right",-10.02,8.)],
            "vise":{"underStockClearance":4.}
        });
        let drill = |axis| Toolpath {
            op: OpId("test".into()),
            tool: ToolId("drill".into()),
            tolerance: Default::default(),
            spans: vec![Span::Cycle {
                axis,
                cycle: HoleCycle {
                    kind: CycleKind::Drill,
                    feed: Feed::PerMinute(100.),
                    dwell_s: None,
                    peck: None,
                    reentry: None,
                    lift: None,
                    shift: None,
                    shift_angle: None,
                    pitch: None,
                },
                holes: vec![HoleTarget {
                    top: Point3::new(22., 2., 1.),
                    depth: 12.02,
                    retract: 1.,
                }],
            }],
        };
        let floor = swept_floor(&setup, &drill(Unit3::X)).unwrap();
        assert!((floor + 10.02).abs() < 1e-9);
        assert_eq!(
            relieved_support(&setup, "test", f64::INFINITY).unwrap(),
            Some(-10.)
        );
        assert_eq!(
            relieved_support(&setup, "test", floor).unwrap(),
            Some(-10.02)
        );
        let fixtures = fixtures_for_reach(&setup, &["test"], floor).unwrap();
        let max_x = |id: &str| {
            fixtures
                .iter()
                .find(|f| f.name == id)
                .unwrap()
                .mesh
                .bounds()
                .max
                .x
        };
        assert_eq!(max_x("left"), 10.);
        assert!((max_x("right") - 9.93).abs() < 1e-9);
        assert!((max_x(VISE_BASE) - 5.95).abs() < 1e-9);
        // A sideways tool cannot prove the assembly clears from tip Z alone.
        let tilted = swept_floor(&setup, &drill(Unit3::Z)).unwrap();
        assert_eq!(relieved_support(&setup, "test", tilted).unwrap(), None);
        let mut spaced = setup;
        spaced["fixture_clearance_mm"] = json!(0.02);
        let fixtures = fixture_meshes(&spaced, &["test"]).unwrap();
        assert_eq!(fixtures[0].mesh.bounds().max.x, 10.);
        assert_eq!(fixtures[0].clearance_mm, 0.02);
    }
}
