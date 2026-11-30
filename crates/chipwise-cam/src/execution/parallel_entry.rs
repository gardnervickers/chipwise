//! Check tool-specific limits on the generated, part-following ramp.
use camlib::pocket::PocketEntry;
use camlib::{
    motion::{Curve, Motion, MoveKind},
    pocket::Operation,
    stock::{CancelSignal, Stock},
    stock_contact,
    stream::StreamManifest,
    tool::PreparedAssembly,
    verification::Status,
};

pub(super) struct Guard {
    tool: PreparedAssembly,
    limit_deg: f64,
    options: Option<stock_contact::Options>,
}

impl Guard {
    pub(super) fn for_operation(
        op: &Operation,
        manifest: &StreamManifest,
    ) -> Result<Option<Self>, String> {
        let Operation::Parallel(op) = op else {
            return Ok(None);
        };
        let Some(PocketEntry::Ramp(entry)) = &op.entry else {
            return Ok(None);
        };
        let limit_deg = entry.angle_rad.to_degrees();
        let tool = manifest
            .tools
            .iter()
            .find(|t| t.id == op.tool)
            .ok_or("parallel operation tool missing")?
            .prepare()?;
        Ok(Some(Self {
            tool,
            limit_deg,
            options: manifest.verification.as_ref().and_then(|v| v.stock_contact),
        }))
    }

    pub(super) fn check(
        &self,
        motion: &Motion,
        stock: &Stock,
        cancel: &impl CancelSignal,
    ) -> Result<(), String> {
        // Parallel emits linear XY plunges for ramp legs. Its air approaches
        // and drop-cutter cliff transitions are vertical, and ordinary surface
        // following is emitted as Cut.
        if motion.kind != MoveKind::Plunge {
            return Ok(());
        }
        let Curve::Line { start, end } = motion.curve else {
            return Err("unexpected non-linear Parallel plunge".into());
        };
        let run = (end[0] - start[0]).hypot(end[1] - start[1]);
        let drop = start[2] - end[2];
        if run == 0. || drop <= 0. {
            return Ok(());
        }
        let angle = drop.atan2(run).to_degrees();
        if angle <= self.limit_deg + 1e-7 {
            return Ok(());
        }
        // A steep descent fully in air places no ramp load on the tool. Query
        // the whole actual profile against the live, pre-move stock, including
        // already checked cuts. Use rapid solely as a stock-query mode so the
        // native checker includes the cutter. The programmed motion is untouched.
        if let Some(options) = self.options {
            let check = Motion {
                kind: MoveKind::Rapid,
                feed_mm_min: None,
                ..motion.clone()
            };
            if stock_contact::check(stock, &self.tool, &check, options, cancel)?.status
                == Status::Clear
            {
                return Ok(());
            }
        }
        Err(format!(
            "parallel entry at motion {} descends at {angle:.3} degrees to X{:.3} Y{:.3} Z{:.3}; cannot prove it clear of stock at the tool's {:.3} degree ramp limit",
            motion.id, end[0], end[1], end[2], self.limit_deg
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn steep_loaded_ramp_is_refused_and_air_or_surface_following_is_allowed() {
        let cancel = AtomicBool::new(false);
        let mut manifest: StreamManifest = serde_json::from_str(include_str!(
            "../../../../cam/vendor/camlib/fixtures/operations/parallel.json"
        ))
        .unwrap();
        manifest
            .verification
            .get_or_insert_with(|| serde_json::from_value(json!({})).unwrap())
            .stock_contact = Some(Default::default());
        let Operation::Parallel(op) = &mut manifest.operations[0] else {
            panic!("fixture")
        };
        op.entry = Some(
            serde_json::from_value(
                json!({"kind":"ramp", "angle_rad":2f64.to_radians(), "min_length_mm":1.}),
            )
            .unwrap(),
        );
        let op = &manifest.operations[0];
        let guard = Guard::for_operation(op, &manifest).unwrap().unwrap();
        let mut stock = Stock::new(manifest.stock.height().unwrap().clone()).unwrap();
        stock.enable_contact_queries(&cancel).unwrap();
        let mut down = Motion {
            id: 1,
            operation: op.id().to_owned(),
            tool: op.tool().to_owned(),
            kind: MoveKind::Plunge,
            feed_mm_min: Some(100.),
            curve: Curve::Line {
                start: [8., 8., 9.],
                end: [9., 8., 8.],
            },
        };
        let refusal = guard.check(&down, &stock, &cancel).unwrap_err();
        assert!(
            refusal.contains("45.000 degrees") && refusal.contains("2.000 degree"),
            "{refusal}"
        );
        down.kind = MoveKind::Cut;
        guard.check(&down, &stock, &cancel).unwrap();
        down.kind = MoveKind::Plunge;
        down.curve = Curve::Line {
            start: [8., 8., 12.],
            end: [9., 8., 11.],
        };
        guard.check(&down, &stock, &cancel).unwrap();
    }
}
