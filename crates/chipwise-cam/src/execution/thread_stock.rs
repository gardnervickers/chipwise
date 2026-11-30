//! Height-field allowance for the swept tooth of a checked internal thread.
use camlib::{
    holes::ThreadMillOperation,
    motion::{Motion, MoveKind},
    stock::{CancelSignal, HeightBounds, Stock, SweepOptions},
    tool::ToolAssembly,
};
use serde::Serialize;
use std::collections::BTreeMap;

const GUARD_MM: f64 = 0.0001;

pub(super) struct Sweep {
    thread: ThreadMillOperation,
    tool: ToolAssembly,
    motions: Vec<Motion>,
    options: SweepOptions,
}

impl Sweep {
    pub(super) fn new(
        thread: &ThreadMillOperation,
        tool: &ToolAssembly,
        motions: &[Motion],
        options: SweepOptions,
    ) -> Self {
        Self {
            thread: thread.clone(),
            tool: tool.clone(),
            motions: motions
                .iter()
                .filter(|motion| matches!(motion.kind, MoveKind::Lead | MoveKind::Cut))
                .cloned()
                .collect(),
            options,
        }
    }

    pub(super) fn prepare(
        &self,
        blank: &Stock,
        cancel: &impl CancelSignal,
    ) -> Result<Allowance, String> {
        // The real tooth and neck were already checked against the bored hole.
        // To measure the tooth's projection in the blank height field, sweep
        // its diameter from the tip through the full modeled column above it.
        let mut tooth = self.tool.clone();
        tooth.cutter.neck = None;
        tooth.cutter.cutting_length_mm = tooth.stickout_mm;
        let tool = tooth.prepare()?;
        let mut cells = BTreeMap::<u32, HeightBounds>::new();
        let [nx, _] = blank.dimensions();
        let [dx, dy] = blank.cell_widths_mm();
        let min = blank.spec().min_mm;
        let radius = self.thread.diameter_mm / 2.;
        for motion in &self.motions {
            let swept = blank.preview_sweep(&tool, motion, 1., self.options, cancel)?;
            for change in swept.changes() {
                let idx = change.index as usize;
                let lo = [min[0] + (idx % nx) as f64 * dx, min[1] + (idx / nx) as f64 * dy];
                let hi = [lo[0] + dx, lo[1] + dy];
                let mut inside = false;
                let mut intersects = false;
                for &[x, y] in &self.thread.centers_mm {
                    let nearest = (x - x.clamp(lo[0], hi[0])).hypot(y - y.clamp(lo[1], hi[1]));
                    let farthest = (x - lo[0]).abs().max((x - hi[0]).abs())
                        .hypot((y - lo[1]).abs().max((y - hi[1]).abs()));
                    inside |= farthest <= radius + GUARD_MM;
                    intersects |= nearest <= radius + GUARD_MM;
                }
                if !intersects {
                    continue;
                }
                let floor = self.thread.bottom_z_mm;
                let lower_mm = change.after.lower_mm.max(floor);
                let upper_mm = if inside {
                    change.after.upper_mm.max(floor)
                } else {
                    blank.spec().max_mm[2]
                };
                let bounds = cells.entry(change.index).or_insert(HeightBounds { lower_mm, upper_mm });
                bounds.lower_mm = bounds.lower_mm.min(lower_mm);
                bounds.upper_mm = bounds.upper_mm.min(upper_mm);
            }
        }
        Ok(Allowance { top: self.thread.top_z_mm, cells })
    }
}

#[derive(Serialize)]
pub(super) struct Allowance {
    top: f64,
    cells: BTreeMap<u32, HeightBounds>,
}

impl Allowance {
    pub(super) fn ceiling(&self, cell: u32, original: [f64; 2]) -> Option<[f64; 2]> {
        if original[1] > self.top + GUARD_MM {
            return None;
        }
        let bounds = self.cells.get(&cell)?;
        Some([bounds.lower_mm, bounds.upper_mm])
    }
}
