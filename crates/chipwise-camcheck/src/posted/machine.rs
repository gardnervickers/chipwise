//! Machine-body clearance inputs shared by lowering and independent posted replay.

use std::{collections::BTreeMap, ops::Range};

use chipwise_contact::clearance::{BodyAssembly, ClearanceScene, ObstacleKind};
use chipwise_cutter::{Assembly, AxialCylinder};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{Aabb3, Part, Point3, PointIn, Rigid, Unit3};
use chipwise_kinematics::{
    MachineBodyChecker, MachineGeometry, MachineModel, PoseClearance, Setup,
};
use chipwise_sim::motion::JointMove;
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_verify::clearance::machine_collision;

use crate::{
    Case, Error,
    sweep::{MachineBodyCollision, Motion},
};

pub(crate) fn spindle_nose(machine: &MachineModel) -> Result<Option<AxialCylinder>, Error> {
    machine
        .machine()
        .additional_fields
        .get("spindle_nose")
        .map(|value| {
            serde_json::to_value(value)
                .and_then(serde_json::from_value)
                .map_err(|error| Error::Invalid(format!("Invalid machine spindle_nose: {error}")))
        })
        .transpose()
}

pub(super) fn initial_stock(case: &Case) -> Result<AnalyticStock, Error> {
    let stock = match case.stock {
        StockShape::Box { min, max } => StockBlank::Box(Aabb3 {
            min: min.into(),
            max: max.into(),
        }),
        StockShape::Cylinder { start, end, radius } => StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
    };
    AnalyticStock::new(stock, case.tolerance_mm * crate::sweep::CHORD_FRACTION)
        .map_err(|error| Error::Oracle(error.to_string()))
}

pub(super) struct Geometry<'a> {
    scene: ClearanceScene<'a>,
    assemblies: BTreeMap<String, Assembly>,
}

impl<'a> Geometry<'a> {
    pub(super) fn new(
        case: &'a Case,
        machine: &MachineModel,
        blank: &'a AnalyticStock,
    ) -> Result<Self, Error> {
        let contact_error =
            |error: chipwise_contact::ContactError| Error::Oracle(error.to_string());
        let mut scene = ClearanceScene::new();
        scene
            .add_part("finished part", &case.part, 0.0, 0.0)
            .map_err(contact_error)?;
        for fixture in &case.fixtures {
            scene
                .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
                .map_err(contact_error)?;
        }
        let stock = blank
            .distance_source()
            .map_err(|error| Error::Oracle(error.to_string()))?;
        // An initial blank encloses later stock. The margin covers the
        // inscribed boundary tessellation on round blanks.
        let margin = match blank.blank() {
            StockBlank::Box(_) => 0.0,
            StockBlank::Cylinder { .. } => blank.tolerance(),
        };
        scene
            .add_source("stock blank", ObstacleKind::Stock, stock, margin, 0.0)
            .map_err(contact_error)?;
        let nose = spindle_nose(machine)?;
        let assemblies = case
            .tools
            .iter()
            .map(|tool| Ok((tool.id().into(), tool.assembly_with_spindle_nose(nose)?)))
            .collect::<Result<_, Error>>()?;
        Ok(Self { scene, assemblies })
    }
}

impl PoseClearance for Geometry<'_> {
    // The established camcheck reposition path has no tool-to-workpiece
    // provider. This adapter supplies only the separate machine-body scene.
    fn pose_margin(&self, _tip: Point3, _axis: Unit3) -> f64 {
        f64::INFINITY
    }

    fn path_clear(&self, _poses: &[(Point3, Unit3)], _bounds: &[f64]) -> Result<(), usize> {
        Ok(())
    }

    fn machine_geometry(&self, tool: &str) -> Option<MachineGeometry<'_>> {
        Some(MachineGeometry {
            assembly: self.assemblies.get(tool)?,
            scene: &self.scene,
            stock: None,
        })
    }
}

pub(crate) struct Trace {
    machine: MachineModel,
    setup: Setup,
    part_from_work: Rigid<Part, Part>,
    moves: Vec<TraceMove>,
}

struct TraceMove {
    motion: JointMove,
    segments: Range<usize>,
    tool: u32,
}

impl Trace {
    pub(crate) fn new(
        machine: &MachineModel,
        setup: &Setup,
        work_from_part: Rigid<Part, Part>,
    ) -> Self {
        Self {
            machine: machine.clone(),
            setup: setup.clone(),
            part_from_work: work_from_part.inverse(),
            moves: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, motion: JointMove, segments: Range<usize>, tool: u32) {
        self.moves.push(TraceMove {
            motion,
            segments,
            tool,
        });
    }

    pub(super) fn first_collision(
        self,
        case: &Case,
        motion: &Motion,
    ) -> Result<Option<MachineBodyCollision>, Error> {
        let work = self
            .machine
            .kinematics(&Setup::default())
            .map_err(|error| Error::Oracle(error.to_string()))?;
        let blank = initial_stock(case)?;
        let geometry = Geometry::new(case, &self.machine, &blank)?;
        let backend = geometry.scene.backend();
        let checker = MachineBodyChecker::with_backend(&self.machine, &self.setup, backend)
            .map_err(|error| Error::Oracle(error.to_string()))?;
        let obstacles = geometry.scene.obstacles().collect::<Vec<_>>();
        let assemblies = case
            .tools
            .iter()
            .map(|tool| {
                BodyAssembly::with_backend(&geometry.assemblies[tool.id()], backend)
                    .map(|assembly| (tool.number(), assembly))
                    .map_err(|error| Error::Oracle(error.to_string()))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let to_part = |tip: [f64; 3]| {
            self.part_from_work
                .apply_point(PointIn::new(tip.into()))
                .into_inner()
                .to_array()
        };
        for entry in self.moves {
            let actual = entry.motion;
            let assembly = assemblies.get(&entry.tool).ok_or_else(|| {
                Error::Oracle(format!(
                    "Line {} uses unknown tool {}",
                    actual.line, entry.tool
                ))
            })?;
            // The shared replay check, which the product runs on its own
            // posted programs.
            if let Some(collision) = machine_collision(
                &checker,
                &obstacles,
                Some(assembly),
                work.as_ref(),
                &actual,
                &to_part,
            ) {
                // Keep the full machine sweep, then locate its witness on
                // the sampled source intervals of this decoded block only.
                // A boundary belongs to the arriving segment.
                let time_s = actual.time_at(collision.fraction);
                let first = entry.segments.start;
                let segments = &motion.moves[entry.segments];
                let offset = segments
                    .partition_point(|m| m.t1 < time_s)
                    .min(segments.len() - 1);
                return Ok(Some(MachineBodyCollision {
                    line: first + offset + 1,
                    time_s,
                    point_mm: collision.tip,
                    first: collision.first,
                    second: collision.second,
                    unresolved: collision.unresolved,
                }));
            }
        }
        Ok(None)
    }
}
