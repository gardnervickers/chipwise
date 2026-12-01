//! Case inputs, catalog mapping, rigid changes of setup, and Lab export.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_cutter::{Assembly, AssemblyGeometry, AxialCylinder, Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, FaceId, Part, Point3, PointIn, Rigid, TriMesh, Unit3, UnitIn, Vec3, VecIn,
    removal::RemovalVolumes, tolerance::ToleranceBudget,
};
use chipwise_sim::{
    stock::StockShape,
    tool::{Tool, ToolKind},
};
use chipwise_toolpath::{
    Clearance, CubicSpline, CycleKind, Pose, Span, Toolpath, ToolpathDocument,
};
use chipwise_tools::{Holder, HolderSegment};

use serde::{Deserialize, Serialize};

use crate::{Error, benchmark::Limits, cusp::CuspSpec, gate::Expected, mutation::Mutation};

/// Mesh, setup, reference motion and gates for one reproducible run.
#[derive(Clone)]
pub struct Case {
    /// Stable slash-separated registry ID.
    pub id: String,
    /// Human-readable name.
    pub title: String,
    /// Descriptive filter tags.
    pub tags: Vec<String>,
    /// Target solid, outward wound, with source face IDs.
    pub part: TriMesh,
    /// Stable names for possibly overlapping source face sets.
    pub face_sets: BTreeMap<String, BTreeSet<FaceId>>,
    /// Initial stock in the part frame.
    pub stock: StockShape,
    /// Fixed workholding in the part frame.
    pub fixtures: Vec<Fixture>,
    /// Tools referenced by the operations.
    pub tools: Vec<ToolDefinition>,
    /// Operation order is the simulator's zero-based operation index.
    pub operations: Vec<Operation>,
    /// Finite cutting permissions keyed by canonical operation ID.
    pub authorized_removal: BTreeMap<String, RemovalVolumes>,
    /// Nominal deviation tolerance in mm before grid error.
    pub tolerance_mm: f64,
    /// Optional Fast replay pitch for features smaller than the default grid.
    pub fast_replay_spacing_mm: Option<f64>,
    /// Case-specific Full replay pitch in mm. Defaults to the standard Full
    /// pitch. An explicit `RunOptions::spacing_mm` takes precedence.
    pub full_replay_spacing_mm: Option<f64>,
    /// Optional override for canonical L1 stage shares. Defaults to the
    /// standard proportions scaled to the case tolerance.
    pub validation_budget: Option<ToleranceBudget>,
    /// Independent analytic or geometric expectations.
    pub expectations: Vec<Expected>,
    /// Optional inter-pass crest measurements.
    pub cusp: Vec<CuspSpec>,
    /// Optional tighter deviation, assembly-clearance and posted-motion gates.
    pub benchmark: Option<Limits>,
    /// Breaks and expected findings.
    pub mutations: Vec<Mutation>,
    /// Additional setups checked by the full tier.
    pub transforms: Vec<NamedTransform>,
}

/// A cutter from a catalog and its resolved holder. Both oracles derive
/// their geometry from the simulator's mapping of these dimensions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// Catalog cutter and assembly dimensions. The catalog ID is the ToolId.
    pub definition: chipwise_tools::Tool,
    /// Resolved holder override; an inline holder in the cutter also works.
    pub holder: Option<Holder>,
    /// Numeric simulator and controller tool number.
    pub tool_number: u32,
}

impl ToolDefinition {
    /// Stable canonical tool ID.
    pub fn id(&self) -> &str {
        &self.definition.id
    }

    /// Numeric tool number used in pose moves.
    pub fn number(&self) -> u32 {
        self.tool_number
    }

    /// Map catalog geometry to the volumetric replay profile.
    ///
    /// Tapered endmills have no equivalent simulator profile.
    pub fn simulator(&self) -> Result<Tool, Error> {
        let tool_error = || Error::Invalid(format!("Unsupported or incomplete tool {}", self.id()));
        if self.id().is_empty()
            || self.number() == 0
            || matches!(
                self.definition.holder,
                Some(chipwise_tools::HolderRef::Id(_))
            ) && self.holder.is_none()
            || (matches!(
                self.definition.kind,
                chipwise_tools::ToolKind::FlatEndmill
                    | chipwise_tools::ToolKind::BallEndmill
                    | chipwise_tools::ToolKind::SingleFluteEndmill
            ) && self
                .definition
                .geometry
                .taper_angle
                .is_some_and(|a| a != 0.0))
        {
            return Err(tool_error());
        }
        let mut tool = Tool::from_definition(self.number(), &self.definition, self.holder.as_ref())
            .ok_or_else(tool_error)?;
        tool.id = self.id().to_owned();
        Ok(tool)
    }

    /// Build the clearance assembly using the same envelopes as stock replay.
    ///
    /// Simulator holder segments use their maximum diameter. Match those
    /// cylinders here. Bullnose corners are analytic here and inscribed
    /// frusta in the stock model, per the simulator's profile-error bound.
    /// Barrel tools share the exact catalog assembly with the stock model.
    pub fn assembly(&self) -> Result<Assembly, Error> {
        self.assembly_with_spindle_nose(None)
    }

    pub(crate) fn assembly_with_spindle_nose(
        &self,
        spindle_nose: Option<AxialCylinder>,
    ) -> Result<Assembly, Error> {
        let invalid = |error: chipwise_cutter::CutterError| {
            Error::Invalid(format!("Tool {}: {error}", self.id()))
        };
        if self.definition.kind == chipwise_tools::ToolKind::BarrelEndmill {
            if self.id().is_empty() || self.number() == 0 {
                return Err(Error::Invalid(format!(
                    "Unsupported or incomplete tool {}",
                    self.id()
                )));
            }
            return Assembly::from_tool_with_spindle(
                &self.definition,
                self.holder.as_ref(),
                spindle_nose,
            )
            .map(|mapped| mapped.assembly)
            .map_err(invalid);
        }
        let tool = self.simulator()?;
        let diameter = tool.diameter;
        let angle = tool.tip_angle.to_radians();
        let shape = match tool.kind {
            ToolKind::Flat | ToolKind::Tap => CutterShape::Flat { diameter },
            ToolKind::Ball => CutterShape::Ball { diameter },
            ToolKind::Bullnose => CutterShape::Bull {
                diameter,
                corner_radius: tool.corner_radius,
            },
            ToolKind::Drill | ToolKind::Chamfer if angle == std::f64::consts::PI => {
                CutterShape::Flat { diameter }
            }
            ToolKind::Drill | ToolKind::Chamfer => CutterShape::Chamfer {
                diameter,
                tip_diameter: tool.tip_diameter,
                half_angle: angle / 2.0,
            },
            ToolKind::Barrel => {
                return Err(Error::Invalid(format!(
                    "Missing barrel assembly for {}",
                    self.id()
                )));
            }
        };
        let cutter = if self.definition.kind == chipwise_tools::ToolKind::ThreadMill {
            // The stock sweep uses the same cylindrical cutting volume.
            // Keep the thread head's cutting shoulder in contact queries.
            Cutter::from_tool(&self.definition).map_err(invalid)?.cutter
        } else {
            Cutter::new(shape, tool.flute_length.min(tool.stickout)).map_err(invalid)?
        };
        let holder = (!tool.holder.is_empty()).then(|| Holder {
            segments: tool
                .holder
                .iter()
                .map(|segment| HolderSegment {
                    lower_diameter: segment.diameter,
                    upper_diameter: segment.diameter,
                    height: segment.length,
                })
                .collect(),
            ..Holder::default()
        });
        Assembly::new(
            cutter,
            AssemblyGeometry {
                stickout: tool.stickout,
                shank_diameter: tool.shank_diameter,
                neck: tool
                    .neck_diameter
                    .zip(tool.neck_length)
                    .map(|(diameter, length)| AxialCylinder { diameter, length }),
                gauge_length: Some(tool.effective_gauge_length()),
                spindle_nose,
            },
            holder.as_ref(),
        )
        .map_err(invalid)
    }
}

/// One operation and its target stock conditions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    /// Canonical program under test.
    pub path: Toolpath,
    /// Intended stock remaining above the part, in mm.
    pub allowance_mm: f64,
    /// Named face sets that must have been reached after this operation.
    pub target_faces: Vec<String>,
}

/// Named fixed obstacle. A box can be supplied as a triangulated solid.
#[derive(Debug, Clone)]
pub struct Fixture {
    /// Stable obstacle name used in collision findings.
    pub name: String,
    /// Outward-wound mesh in the part frame.
    pub mesh: TriMesh,
}

impl Fixture {
    /// Build a closed axis-aligned box obstacle.
    pub fn box_from_bounds(
        name: impl Into<String>,
        min: Point3,
        max: Point3,
    ) -> Result<Self, Error> {
        if !min.is_finite() || !max.is_finite() || !min.cmplt(max).all() {
            return Err(Error::Invalid(
                "fixture box needs finite, positive dimensions".into(),
            ));
        }
        Ok(Self {
            name: name.into(),
            mesh: crate::coupon::box_mesh(min, max)?,
        })
    }
}

/// Extra rigid setup for the full tier.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedTransform {
    /// Unique name within the case.
    pub name: String,
    /// Rigid change of coordinates from the reference part frame.
    pub rigid: Rigid<Part, Part>,
}

/// Versioned static Lab data. The replay and report reference the same
/// operation order, spans, move indices and source face IDs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayBundle {
    /// Schema version.
    pub schema_version: u32,
    /// Stable case ID.
    pub case_id: String,
    /// Human-readable name.
    pub title: String,
    /// Descriptive filter tags.
    pub tags: Vec<String>,
    /// Target mesh.
    pub part: DisplayMesh,
    /// Face IDs by set name.
    pub face_sets: BTreeMap<String, BTreeSet<FaceId>>,
    /// Initial stock, encoded with the simulator's tagged stock schema.
    pub stock: serde_json::Value,
    /// Workholding meshes by name.
    pub fixtures: BTreeMap<String, DisplayMesh>,
    /// Source tool catalog records, holders and tool numbers.
    pub tools: Vec<ToolDefinition>,
    /// Canonical toolpath document.
    pub toolpath: ToolpathDocument,
}

/// Indexed mesh for display in part-frame millimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayMesh {
    /// XYZ vertices in mm.
    pub positions: Vec<[f64; 3]>,
    /// Indices into positions.
    pub triangles: Vec<[u32; 3]>,
    /// One face ID per triangle.
    pub face_ids: Vec<FaceId>,
}

impl From<&TriMesh> for DisplayMesh {
    fn from(mesh: &TriMesh) -> Self {
        Self {
            positions: mesh.vertices().iter().map(|p| p.to_array()).collect(),
            triangles: mesh.triangles().to_vec(),
            face_ids: mesh.face_of().to_vec(),
        }
    }
}

impl Case {
    /// Start a real-part case from a tessellated target, with no analytic
    /// expectations. Set the tools, operations and face targets before running.
    pub fn from_mesh(
        id: impl Into<String>,
        title: impl Into<String>,
        part: TriMesh,
        stock: StockShape,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            tags: Vec::new(),
            part,
            face_sets: BTreeMap::new(),
            stock,
            fixtures: Vec::new(),
            tools: Vec::new(),
            operations: Vec::new(),
            authorized_removal: BTreeMap::new(),
            tolerance_mm: 0.05,
            fast_replay_spacing_mm: None,
            full_replay_spacing_mm: None,
            validation_budget: None,
            expectations: Vec::new(),
            cusp: Vec::new(),
            benchmark: None,
            mutations: Vec::new(),
            transforms: Vec::new(),
        }
    }

    /// Find a catalog tool by canonical ID.
    pub fn tool(&self, id: &str) -> Option<&ToolDefinition> {
        self.tools.iter().find(|tool| tool.id() == id)
    }

    /// Export the static display bundle.
    pub fn display_bundle(&self) -> Result<DisplayBundle, Error> {
        Ok(DisplayBundle {
            schema_version: 1,
            case_id: self.id.clone(),
            title: self.title.clone(),
            tags: self.tags.clone(),
            part: (&self.part).into(),
            face_sets: self.face_sets.clone(),
            stock: serde_json::to_value(self.stock).map_err(|e| Error::Invalid(e.to_string()))?,
            fixtures: self
                .fixtures
                .iter()
                .map(|fixture| (fixture.name.clone(), (&fixture.mesh).into()))
                .collect(),
            tools: self.tools.clone(),
            toolpath: ToolpathDocument::new(
                self.operations.iter().map(|op| op.path.clone()).collect(),
            ),
        })
    }

    /// Change part frame for all geometry and canonical motion.
    ///
    /// A rotated box becomes its enclosing AABB. Prefer cylindrical blanks
    /// for oblique L7 sweeps. Use only scoped face checks with a box AABB,
    /// and keep the added material away from those faces and from traverses.
    /// Whole-stock volume is the volume of the enclosing replay blank.
    pub fn transformed(&self, rigid: &Rigid<Part, Part>) -> Result<Self, Error> {
        let mut result = self.clone();
        let point = |p| map_point(rigid, p);
        result.part = self.part.transformed(rigid).map_err(geom_error)?;
        result.stock = match self.stock {
            StockShape::Box { min, max } => {
                let bounds = Aabb3::from_points((0..8).map(|i| {
                    point(Point3::from_array(std::array::from_fn(|axis| {
                        if i & (1 << axis) == 0 {
                            min[axis]
                        } else {
                            max[axis]
                        }
                    })))
                }));
                StockShape::Box {
                    min: bounds.min.to_array(),
                    max: bounds.max.to_array(),
                }
            }
            StockShape::Cylinder { start, end, radius } => StockShape::Cylinder {
                start: point(Point3::from_array(start)).to_array(),
                end: point(Point3::from_array(end)).to_array(),
                radius,
            },
        };
        for fixture in &mut result.fixtures {
            fixture.mesh = fixture.mesh.transformed(rigid).map_err(geom_error)?;
        }
        for op in &mut result.operations {
            for span in &mut op.path.spans {
                transform_span(span, rigid)?;
            }
        }
        for volumes in result.authorized_removal.values_mut() {
            *volumes = volumes.transformed(rigid).ok_or_else(|| {
                Error::Invalid("Transformed removal volume exceeds coordinate range".into())
            })?;
        }
        result.expectations = self
            .expectations
            .iter()
            .map(|e| e.transformed(rigid))
            .collect();
        result.cusp = self.cusp.iter().map(|s| s.transformed(rigid)).collect();
        result.mutations = self
            .mutations
            .iter()
            .map(|m| m.transformed(rigid))
            .collect();
        result.transforms.clear();
        Ok(result)
    }

    pub(crate) fn check_inputs(&self) -> Result<(), Error> {
        let invalid = |message: &str| Error::Invalid(format!("{}: {message}", self.id));
        if self.id.is_empty() || self.part.triangles().is_empty() || self.operations.is_empty() {
            return Err(invalid(
                "expected an ID, target mesh, and at least one operation",
            ));
        }
        if !self.tolerance_mm.is_finite() || self.tolerance_mm <= 0.0 {
            return Err(invalid("tolerance must be finite and positive"));
        }
        if self
            .full_replay_spacing_mm
            .is_some_and(|spacing| !spacing.is_finite() || spacing <= 0.0)
        {
            return Err(invalid("Full replay spacing must be finite and positive"));
        }
        if self.benchmark.is_some_and(|limits| !limits.valid()) {
            return Err(invalid("benchmark limits must be finite and nonnegative"));
        }
        if !stock_volume(self.stock).is_finite() || stock_volume(self.stock) <= 0.0 {
            return Err(invalid("stock volume must be finite and positive"));
        }
        let faces: BTreeSet<_> = self.part.face_of().iter().copied().collect();
        if self
            .face_sets
            .iter()
            .any(|(name, ids)| name.is_empty() || ids.is_empty() || !ids.is_subset(&faces))
        {
            return Err(invalid("face sets need names and populated mesh face IDs"));
        }
        let mut ids = BTreeSet::new();
        let mut numbers = BTreeSet::new();
        for tool in &self.tools {
            if !ids.insert(tool.id()) || !numbers.insert(tool.number()) {
                return Err(invalid("duplicate tool ID or number"));
            }
        }
        ids.clear();
        for op in &self.operations {
            if !ids.insert(op.path.op.0.as_str())
                || self.tool(&op.path.tool.0).is_none()
                || !op.allowance_mm.is_finite()
                || op.allowance_mm < 0.0
                || op
                    .target_faces
                    .iter()
                    .any(|name| !self.face_sets.contains_key(name))
            {
                return Err(invalid(
                    "operation needs a unique ID, known tool, nonnegative allowance and known targets",
                ));
            }
        }
        ids.clear();
        if self
            .fixtures
            .iter()
            .any(|f| f.name.is_empty() || !ids.insert(&f.name[..]))
        {
            return Err(invalid("fixture names must be nonempty and unique"));
        }
        Ok(())
    }
}

pub(crate) fn stock_volume(stock: StockShape) -> f64 {
    match stock {
        StockShape::Box { min, max } => {
            let delta = Point3::from_array(max) - Point3::from_array(min);
            if !delta.cmpgt(Vec3::ZERO).all() {
                return f64::NAN;
            }
            delta.x * delta.y * delta.z
        }
        StockShape::Cylinder { start, end, radius } if radius > 0.0 => {
            std::f64::consts::PI
                * radius
                * radius
                * Point3::from_array(start).distance(Point3::from_array(end))
        }
        StockShape::Cylinder { .. } => f64::NAN,
    }
}

pub(crate) fn map_point(rigid: &Rigid<Part, Part>, point: Point3) -> Point3 {
    rigid.apply_point(PointIn::new(point)).into_inner()
}

pub(crate) fn map_unit(rigid: &Rigid<Part, Part>, unit: Unit3) -> Unit3 {
    rigid.apply_unit(UnitIn::new(unit)).into_inner()
}

fn transform_span(span: &mut Span, rigid: &Rigid<Part, Part>) -> Result<(), Error> {
    let point = |p| map_point(rigid, p);
    let unit = |u| map_unit(rigid, u);
    let pose = |p: &mut Pose| {
        p.tip = point(p.tip);
        p.axis = unit(p.axis);
    };
    match span {
        Span::ConstantAxis { axis, moves } => {
            *axis = unit(*axis);
            for m in moves {
                m.curve = m.curve.transformed(rigid);
            }
        }
        Span::Simultaneous { samples, .. } => {
            for s in samples {
                s.tip = point(s.tip);
                s.axis = unit(s.axis);
                if let Some(c) = &mut s.contact {
                    c.point = point(c.point);
                    c.normal = unit(c.normal);
                }
            }
        }
        Span::Spline { axis, curve, .. } => {
            *axis = unit(*axis);
            *curve = CubicSpline::new(curve.control_points().map(point))
                .map_err(|error| Error::Invalid(format!("Cannot transform spline: {error}")))?;
        }
        Span::Cycle { axis, holes, cycle } => {
            let old = *axis;
            *axis = unit(*axis);
            if cycle.kind == CycleKind::FineBore
                && let Some(angle) = &mut cycle.shift_angle
            {
                let (x, y) = fine_bore_basis(old);
                let direction = rigid
                    .apply_vec(VecIn::new(x * angle.cos() + y * angle.sin()))
                    .into_inner();
                let (x, y) = fine_bore_basis(*axis);
                *angle = direction.dot(y).atan2(direction.dot(x));
            }
            for hole in holes {
                hole.top = point(hole.top);
            }
        }
        Span::Reposition { from, to, via, .. } => {
            pose(from);
            pose(to);
            match via {
                Clearance::Plane {
                    point: plane,
                    normal,
                } => {
                    *plane = point(*plane);
                    *normal = unit(*normal);
                }
                Clearance::Cylinder {
                    point: center,
                    axis,
                    ..
                } => {
                    *center = point(*center);
                    *axis = unit(*axis);
                }
                Clearance::Sphere { center, .. } => *center = point(*center),
            }
        }
        Span::Event(_) => {}
    }
    Ok(())
}

pub(crate) fn fine_bore_basis(axis: Unit3) -> (Vec3, Vec3) {
    let axis = axis.get().normalize();
    let reference = if axis.x.abs() > 0.99 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let x = (reference - axis * axis.dot(reference)).normalize();
    (x, axis.cross(x))
}

pub(crate) fn geom_error(error: chipwise_geom::GeomError) -> Error {
    Error::Invalid(error.to_string())
}
