//! Optional raw input for offline trial analysis. No scoring in the kernel.
//! Attribute recorded first removals to the original move, including each
//! stroke of a cycle with one shared NC line. The replay uses seconds.
use super::{Frame, Result};
use chipwise_dexel::{
    stock::{UNCUT, axes, ray_point},
    tool::Tool,
};
use chipwise_kinematics::Kinematics;
use chipwise_sim::{
    motion::{JointMove, MoveKind, MoveSemantic},
    verdict::Simulation,
};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Record {
    op: Option<usize>,
    line: usize,
    role: Option<MoveSemantic>,
    rapid: bool,
    rotary: bool,
    tool: Option<u32>,
    diameter: Option<f64>,
    /// Time and tool tip in model coordinates.
    start: [f64; 4],
    /// End time, XYZ, three first-removal volume estimates in mm³.
    /// Each inner contribution is already weighted by 1/3.
    pub(super) spans: Vec<[f64; 7]>,
}

pub(super) fn capture(
    machine: &dyn Kinematics,
    stock: &Simulation,
    moves: &[JointMove],
    tools: &[Tool],
    frame: Frame,
) -> Result<Vec<Record>> {
    if stock.move_count() != moves.len() || !stock.collisions.is_empty() {
        return Err("Timeline requires the matching complete motion without stock contacts".into());
    }
    let grid = stock.grid();
    let pitch = grid.pitch.into_iter().fold(f64::INFINITY, f64::min);
    let mut records = Vec::with_capacity(moves.len());
    let mut budget = 2_000_000_usize;
    for m in moves {
        let tool = m.tool.and_then(|n| tools.get(n));
        let diameter = tool.map(|t| t.diameter);
        let [x, y, z] = frame.model(m.pose(machine, 0.).tip);
        let rapid = m.kind == MoveKind::Rapid;
        // Native adaptive kinematic sampling bounds tip travel to spacing/2,
        // preserves curved motion, and includes the actual timing profile.
        let spacing = if m.is_non_cutting() {
            2.0
        } else {
            pitch.min(diameter.unwrap_or(4.) / 8.).min(0.5)
        };
        let poses = m.samples_with_chord_tolerance(machine, spacing, 0.002)?;
        budget = budget
            .checked_sub(poses.len() - 1)
            .ok_or("Timeline exceeds two million spans")?;
        let mut spans = Vec::with_capacity(poses.len() - 1);
        for pair in poses.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            if !b.time.is_finite() || b.time < a.time {
                return Err("Non-monotone replay clock".into());
            }
            let [x, y, z] = frame.model(b.pose.tip);
            spans.push([b.time, x, y, z, 0., 0., 0.]);
        }
        records.push(Record {
            op: m.op,
            line: m.line,
            role: m.semantic,
            rapid,
            rotary: m.has_rotary_motion(),
            tool: tool.map(|t| t.number),
            diameter,
            start: [m.t0, x, y, z],
            spans,
        });
    }
    // Same integration weights as SweptStock::removed_volume_by_operation.
    // Midpoint quadrature assigns *time* within each run. Its total volume
    // does not depend on this sampling. Sparse witnesses and the replay's
    // first-contact interpolation limit time resolution at either end.
    for axis in 0..3 {
        let (u, v) = axes(axis);
        let area = grid.pitch[u] * grid.pitch[v] / 3.;
        for j in 0..grid.dims[v] {
            for i in 0..grid.dims[u] {
                let mut point = ray_point(grid, axis, i, j);
                for run in stock.runs(axis, i + grid.dims[u] * j) {
                    if run.source == UNCUT {
                        continue;
                    }
                    let removed = stock.removal(run.source);
                    if removed.is_contact() {
                        return Err("Unexpected collision source".into());
                    }
                    let record = &mut records[removed.move_index()];
                    if record.line != removed.line() || record.op != removed.op() {
                        return Err("Mismatched removal source".into());
                    }
                    let spans = &mut record.spans;
                    let length = run.range.high - run.range.low;
                    if spans.len() == 1 {
                        spans[0][4 + axis] += area * length;
                        continue;
                    }
                    let n = (length / (0.25 * pitch)).ceil().max(1.) as usize;
                    let step = length / n as f64;
                    for k in 0..n {
                        point[axis] = run.range.low + (k as f64 + 0.5) * step;
                        let t = removed.time_at(point);
                        if !t.is_finite()
                            || t < record.start[0] - 1e-8
                            || t > spans.last().ok_or("Missing motion")?[0] + 1e-8
                        {
                            return Err("First removal outside its move".into());
                        }
                        let at = spans.partition_point(|s| s[0] < t).min(spans.len() - 1);
                        spans[at][4 + axis] += area * step;
                    }
                }
            }
        }
    }
    Ok(records)
}
