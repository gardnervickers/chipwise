//! Exact continuation of a cutoff between canonical operations.
use super::{Lowered, LoweringError, State};

/// Checkpoint immediately after one completed operation. Vector ends name
/// ranges in its source lowering. The clock and extrema retain their exact
/// running values, including the order of every floating-point addition.
#[derive(Clone)]
pub struct OperationBoundary {
    pub(super) current: Option<State>,
    pub(super) spindle: Option<f64>,
    pub(super) positioned_tool: Option<usize>,
    items: usize,
    splines: usize,
    tools: usize,
    findings: usize,
    time: f64,
    orientation_rad: f64,
    orientation_mm: f64,
    tessellation_mm: f64,
}

/// The caller verifies the unchanged setup-wide inputs, the ordered prefix
/// of toolpaths and all stock reads before supplying a prefix. Its history
/// must come from the same source lowering. New boundaries append to `record`.
pub struct LowerPrefix<'a> {
    /// Source program and the first N boundaries of its operation trace.
    pub previous: Option<(&'a Lowered, &'a [OperationBoundary])>,
    /// Complete boundaries of the result, including its reused prefix.
    pub record: &'a mut Vec<OperationBoundary>,
}

impl LowerPrefix<'_> {
    pub(super) fn restore(
        &mut self,
        result: &mut Lowered,
        operations: usize,
    ) -> Result<Option<&OperationBoundary>, LoweringError> {
        self.record.clear();
        let Some((source, boundaries)) = self.previous else {
            return Ok(None);
        };
        let Some(end) = boundaries.last() else {
            return Ok(None);
        };
        let n = boundaries.len();
        if n > operations
            || n > source.ops.len()
            || end.items > source.items.len()
            || end.splines > source.splines.len()
            || end.tools > source.tools.len()
            || end.findings > source.findings.len()
        {
            return Err(LoweringError::InvalidOptions(
                "Inconsistent lowering prefix",
            ));
        }
        result.items.extend_from_slice(&source.items[..end.items]);
        result
            .splines
            .extend_from_slice(&source.splines[..end.splines]);
        result.tools.extend_from_slice(&source.tools[..end.tools]);
        result.ops.extend_from_slice(&source.ops[..n]);
        result
            .findings
            .extend_from_slice(&source.findings[..end.findings]);
        result.total_time_s = end.time;
        result.max_orientation_deviation_rad = end.orientation_rad;
        result.max_orientation_deviation_mm = end.orientation_mm;
        result.max_tessellation_deviation_mm = end.tessellation_mm;
        self.record.extend_from_slice(boundaries);
        Ok(Some(end))
    }
    pub(super) fn complete(
        &mut self,
        result: &Lowered,
        current: Option<State>,
        spindle: Option<f64>,
        positioned_tool: Option<usize>,
    ) {
        self.record.push(OperationBoundary {
            current,
            spindle,
            positioned_tool,
            items: result.items.len(),
            splines: result.splines.len(),
            tools: result.tools.len(),
            findings: result.findings.len(),
            time: result.total_time_s,
            orientation_rad: result.max_orientation_deviation_rad,
            orientation_mm: result.max_orientation_deviation_mm,
            tessellation_mm: result.max_tessellation_deviation_mm,
        });
    }
}
