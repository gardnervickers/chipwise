//! Trial commits retain one bounded byte slice. Validate the decoded inputs
//! during capture so a query that cannot round-trip falls back to the
//! whole-stock key. The initial commit always runs on the caller's inputs.

use std::{io, sync::Arc};

use chipwise_stockview::{CommitOptions, StockView, ToolTable, Toolpath};

use super::{Answer, MAX_EVIDENCE_BYTES};
use crate::traces::input_key;

pub(super) struct TrialInputs(Box<[u8]>);

impl TrialInputs {
    pub(super) fn new(path: &Toolpath, tools: &ToolTable) -> Option<Self> {
        let mut writer = Bounded(Vec::new());
        serde_json::to_writer(&mut writer, &(path, tools)).ok()?;
        // Unit vectors and analytic geometry validate on deserialization.
        // Reject a normalization or a non-finite float that JSON erased.
        let decoded: (Toolpath, ToolTable) = serde_json::from_slice(&writer.0).ok()?;
        let expected = input_key(&(path, tools))?;
        (input_key(&decoded) == Some(expected)).then(|| Self(writer.0.into_boxed_slice()))
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.0.len()
    }

    pub(super) fn commit(
        &self,
        stock: &dyn StockView,
        options: CommitOptions,
        prepared: bool,
    ) -> Answer<Arc<dyn StockView>> {
        // The immutable payload was successfully decoded during capture.
        let (path, tools) = serde_json::from_slice(&self.0).expect("validated trial commit inputs");
        if prepared {
            stock.commit_prepared(&path, &tools, options)
        } else {
            stock.commit(&path, &tools, options)
        }
    }
}

struct Bounded(Vec<u8>);

impl io::Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_EVIDENCE_BYTES - self.0.len() {
            return Err(io::Error::other("trial commit exceeds the evidence budget"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use chipwise_toolpath::{MachineEvent, Span};

    use super::*;

    #[test]
    fn exact_trial_inputs_keep_signed_zero_and_reject_oversize_or_nonfinite_data() {
        let tools = ToolTable::new();
        let dwell = |seconds| Span::Event(MachineEvent::Dwell { seconds });
        let mut path = Toolpath {
            op: chipwise_toolpath::OpId("cut".into()),
            tool: chipwise_toolpath::ToolId("mill".into()),
            spans: vec![dwell(-0.0)],
            tolerance: Default::default(),
        };
        let capture = TrialInputs::new(&path, &tools).unwrap();
        let (decoded, _): (Toolpath, ToolTable) = serde_json::from_slice(&capture.0).unwrap();
        let [Span::Event(MachineEvent::Dwell { seconds })] = decoded.spans.as_slice() else {
            panic!("lost dwell");
        };
        assert_eq!(seconds.to_bits(), (-0.0_f64).to_bits());
        assert_eq!(
            capture.retained_bytes(),
            serde_json::to_vec(&(&path, &tools)).unwrap().len()
        );
        path.spans = vec![dwell(f64::NAN)];
        assert!(TrialInputs::new(&path, &tools).is_none());
        path.spans = vec![Span::Event(MachineEvent::Comment(
            "x".repeat(MAX_EVIDENCE_BYTES),
        ))];
        assert!(TrialInputs::new(&path, &tools).is_none());
    }
}
