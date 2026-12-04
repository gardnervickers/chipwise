//! Preserve the spike's certified connectors at the prepared native boundary.

use std::{error::Error, fs, path::Path, time::Instant};

use chipwise_cam::{
    Part, Planned, effective_tool_library,
    engine::{OperationFrame, environment},
};
use chipwise_camcheck::{
    Case, Fixture, L4Options, NamedTransform, Operation, ToolDefinition, posted::post_case,
    roughing::CycleSplit,
};
use chipwise_camcore::link::{
    DecodedPreparedLeg, PreparedIntent, PreparedLeg, PreparedSource, PreparedStream,
};
use chipwise_geom::{Point3, PointIn, Rigid, Unit3, Vec3};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{Feed, MoveKind as Kind, OpId, ToolId, Toolpath};

use crate::{
    clearance::{ClearedColumns, PostedModel},
    section::{MoveKind, PathPoint},
    tolerance::POSTED_TOLERANCE_MM,
};

use super::poses::Mapping;

pub(super) struct Schedule {
    pub(super) stream: PreparedStream,
    tail: Option<(PathPoint, PreparedSource)>,
}

impl Schedule {
    pub(super) fn new(op: OpId, tool: ToolId, axis: Unit3) -> Self {
        Self {
            stream: PreparedStream {
                op,
                tool,
                axis,
                legs: Vec::new(),
            },
            tail: None,
        }
    }

    pub(super) fn bridge(
        &mut self,
        level: usize,
        pass: usize,
        path: &[PathPoint],
        frame: &OperationFrame,
        stock: &ClearedColumns,
        clearance: f64,
    ) -> Result<(), String> {
        let (Some((from, _)), Some(&to)) = (self.tail, path.first()) else {
            return Ok(());
        };
        if !stock.clear_posted_axial(from.xy(), from.z_chart_depth)
            || !stock.clear_posted_axial(to.xy(), to.z_chart_depth)
        {
            return Err(format!(
                "Prepared interlevel connector has no clear axial column at level {level}"
            ));
        }
        let high = (stock.model.blank_max[2] + clearance)
            .max(from.z_chart_depth)
            .max(to.z_chart_depth);
        let left = PathPoint {
            z_chart_depth: high,
            kind: MoveKind::Link,
            ..from
        };
        let right = PathPoint {
            z_chart_depth: high,
            kind: MoveKind::Rapid,
            ..to
        };
        let descent = PathPoint {
            kind: MoveKind::Link,
            ..to
        };
        for (j, pair) in [from, left, right, descent].windows(2).enumerate() {
            self.push(
                pair[0],
                pair[1],
                frame,
                stock.model,
                PreparedSource {
                    level: id(level)?,
                    pass: id(pass)?,
                    chord: id(path.len() + j)?,
                },
            );
        }
        Ok(())
    }

    pub(super) fn append(
        &mut self,
        level: usize,
        path: &[PathPoint],
        mapping: &Mapping,
        frame: &OperationFrame,
        model: PostedModel,
    ) -> Result<(), String> {
        for (j, pair) in path.windows(2).enumerate() {
            let chord = j + 1;
            let pass = mapping
                .pass_for(chord)
                .ok_or("Prepared level lacks cut blocks")?;
            self.push(
                pair[0],
                pair[1],
                frame,
                model,
                PreparedSource {
                    level: id(level)?,
                    pass,
                    chord: id(chord)?,
                },
            );
        }
        if let Some(&tail) = path.last() {
            let pass = mapping
                .pass_for(path.len())
                .ok_or("Prepared level lacks cut blocks")?;
            self.tail = Some((
                tail,
                PreparedSource {
                    level: id(level)?,
                    pass,
                    chord: id(path.len() + 3)?,
                },
            ));
        }
        Ok(())
    }

    pub(super) fn retract(
        &mut self,
        frame: &OperationFrame,
        stock: &ClearedColumns,
        clearance: f64,
    ) -> Result<(), String> {
        let Some((from, source)) = self.tail else {
            return Ok(());
        };
        let top = stock.model.blank_max[2] + clearance;
        if from.z_chart_depth >= top {
            return Ok(());
        }
        if !stock.clear_posted_axial(from.xy(), from.z_chart_depth) {
            return Err("Prepared terminal retract has no clear axial column".into());
        }
        self.push(
            from,
            PathPoint {
                kind: MoveKind::Retract,
                z_chart_depth: top,
                ..from
            },
            frame,
            stock.model,
            source,
        );
        Ok(())
    }

    fn push(
        &mut self,
        from: PathPoint,
        to: PathPoint,
        frame: &OperationFrame,
        model: PostedModel,
        source: PreparedSource,
    ) {
        let position = |p: PathPoint| {
            frame
                .frame
                .apply_point(PointIn::new(Point3::new(p.x, p.y, p.z_chart_depth)))
                .into_inner()
        };
        let (a, b) = (position(from), position(to));
        if a == b {
            return;
        }
        let cut_feed = Feed::PerMinute(model.cut_feed_mm_min);
        let entry_feed = Feed::PerMinute(model.entry_feed_mm_min);
        let (kind, feed, intent) = match to.kind {
            MoveKind::Rapid => (Kind::Rapid, Feed::Rapid, PreparedIntent::Travel),
            MoveKind::Retract => (Kind::Retract, cut_feed, PreparedIntent::Travel),
            MoveKind::Link if from.xy() == to.xy() && to.z_chart_depth < from.z_chart_depth => {
                (Kind::Plunge, entry_feed, PreparedIntent::Travel)
            }
            MoveKind::Link => (Kind::Link, cut_feed, PreparedIntent::Travel),
            MoveKind::Cut | MoveKind::WallContour => (Kind::Cut, cut_feed, PreparedIntent::Remove),
            MoveKind::Lead => (Kind::Lead, cut_feed, PreparedIntent::Remove),
            MoveKind::Plunge => (Kind::Plunge, entry_feed, PreparedIntent::Remove),
            MoveKind::Ramp => (Kind::Ramp, entry_feed, PreparedIntent::Remove),
        };
        self.stream.legs.push(PreparedLeg {
            from: a,
            to: b,
            kind,
            feed,
            intent,
            source,
        });
    }
}

fn id(value: usize) -> Result<u32, String> {
    u32::try_from(value).map_err(|_| "Prepared motion source index overflow".into())
}

pub(super) fn post(
    part: &Part,
    planned: &Planned,
    path: &Toolpath,
    id: &str,
    out: &Path,
) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let stream: PreparedStream = crate::read_json(&out.join("prepared-stream.json"))?;
    let op = planned
        .job
        .operations
        .iter()
        .find(|op| op.id == id)
        .ok_or("missing operation")?;
    let setup = planned.plan["setups"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setup| setup["id"] == op.setup)
        .ok_or("missing setup")?;
    let stock = planned.job.stock.bounds(part.bbox)?;
    let mut case = Case::from_mesh(
        "prepared-native",
        &planned.job.step.filename,
        environment::part_mesh(part)?,
        StockShape::Box {
            min: stock.min,
            max: stock.max,
        },
    );
    case.tolerance_mm = planned.job.finish_tolerance_mm;
    case.fixtures = environment::fixture_meshes(setup, &[id])?
        .into_iter()
        .map(|fixture| Fixture {
            name: fixture.name,
            mesh: fixture.mesh,
        })
        .collect();
    let program = planned
        .programs
        .iter()
        .find(|p| p.setup == op.setup)
        .ok_or("missing program")?;
    case.operations.push(Operation {
        path: path.clone(),
        allowance_mm: program.allowances[id],
        target_faces: Vec::new(),
    });
    let library = environment::import_library(&effective_tool_library(&planned.job)?)?;
    let definition = environment::tool_definition(&library, op, &path.tool.0)?;
    case.tools.push(ToolDefinition {
        tool_number: definition.number.ok_or("tool has no number")?,
        holder: library.holder_for(&definition).cloned(),
        definition,
    });
    let [a, b, _, x, d, e, _, y, g, h, _, z, ..] = environment::setup_mount(setup)?.work_from_part;
    case.transforms.push(NamedTransform {
        name: "prepared".into(),
        rigid: Rigid::from_axes(
            Vec3::new(x, y, z),
            Unit3::new(Vec3::new(a, d, g)).ok_or("invalid X axis")?,
            Unit3::new(Vec3::new(b, e, h)).ok_or("invalid Y axis")?,
            POSTED_TOLERANCE_MM,
        )?,
    });
    let posted = post_case(
        &case,
        L4Options {
            machine: "xyz",
            dialect: "linuxcnc-tcp",
            setup: Some("prepared"),
            native_splines: false,
        },
    )?;
    let posting_ms = start.elapsed().as_secs_f64() * 1e3;
    let replay = posted.replay(&case, 0.25)?;
    let decoded = replay
        .sweep
        .motion
        .origins
        .iter()
        .filter(|m| m.op_id == id)
        .map(|m| DecodedPreparedLeg {
            span: m.span,
            from: m.from.tip,
            to: m.to.tip,
        })
        .collect::<Vec<_>>();
    stream.verify_decoded_coverage(&decoded, POSTED_TOLERANCE_MM)?;
    let metrics = replay.measure(&case, 0.25)?;
    let gates = chipwise_camcheck::gate::standard_gates(&case, &metrics);
    super::save(
        out,
        "native-coverage.json",
        &serde_json::json!({
            "supplied": stream.legs.len(), "decoded_segments": decoded.len(),
            "omitted_cuts": 0, "omitted_entries": 0,
        }),
    )?;
    super::save(
        out,
        "native-replay.json",
        &serde_json::json!({
            "posting_ms": posting_ms, "metrics": metrics, "cycle_split": CycleSplit::measure(&replay),
            "gates": gates, "fidelity": replay.fidelity_gates,
        }),
    )?;
    if let Some(gate) = gates
        .iter()
        .chain(&replay.fidelity_gates)
        .find(|gate| !gate.pass)
    {
        return Err(format!(
            "Prepared NC replay refused by {}: {:?}",
            gate.name, gate.location
        )
        .into());
    }
    fs::write(out.join("native.nc"), &posted.program.text)?;
    Ok(())
}
