//! The feed for entry ramps and helices.
//!
//! A ramp loads the cutter like a shallow slot, not a plunge, so entries
//! are fed from the cutter's slot feed in the cutting data: the feeds
//! engine's shallow-ramp share of it, held so the axial rate never passes
//! the plunge feed, within the machine's feed limit. The result is never
//! below the plunge feed nor above the toolpath's cutting feed. Without a
//! slot reference entries ramp at the plunge feed.

use super::PlanOperation;
use super::spec::params::{
    FEED, PLUNGE, Param, SLOTTING_FEED, SLOTTING_SPINDLE_RPM, SPINDLE_RPM, SettingSource,
};
use chipwise_camcore::{link::TimingLog, pipeline::MoveFeeds};
use chipwise_feeds::ramp_feed::{RampFeedInput, SHALLOW_RAMP_FEED_FRACTION, select_ramp_feed};
use chipwise_toolpath::MoveKind;
use std::sync::Arc;

/// Readout key for the feed a toolpath's entry ramps were posted at.
pub const RAMP_FEED_READOUT: &str = "rampFeedMmMin";

/// Entry ramp feed for ramps at `angle_deg` on a toolpath running at
/// `rpm` (or the cutting data's spindle speed), `plunge` and `feed`, from
/// the calculated cutting data `cut`.
pub fn entry_ramp_feed<'a>(
    cut: impl SettingSource<'a>,
    rpm: Option<f64>,
    plunge: f64,
    feed: f64,
    machine_feed: f64,
    angle_deg: f64,
) -> f64 {
    let slot = SLOTTING_FEED.decode(SLOTTING_FEED.get(cut));
    let slot_rpm = SLOTTING_SPINDLE_RPM.decode(SLOTTING_SPINDLE_RPM.get(cut));
    let rpm = rpm
        .or_else(|| SPINDLE_RPM.decode(SPINDLE_RPM.get(cut)))
        .or(slot_rpm)
        .unwrap_or(0.0);
    let Some((slot, slot_rpm)) = slot
        .zip(slot_rpm)
        .filter(|&(slot, slot_rpm)| slot > 0.0 && slot_rpm > 0.0 && rpm > 0.0)
    else {
        return plunge;
    };
    select_ramp_feed(&RampFeedInput {
        cutting_feed_ceiling_mm_min: SHALLOW_RAMP_FEED_FRACTION * slot * (rpm / slot_rpm).min(1.0),
        axial_feed_ceiling_mm_min: plunge,
        ramp_angle_deg: angle_deg,
        machine_feed_ceiling_mm_min: machine_feed,
        tool_feed_ceiling_mm_min: None,
        tool_max_ramp_angle_deg: None,
    })
    .map_or(plunge, |ramp| {
        ramp.path_feed_mm_min.clamp(plunge, feed.max(plunge))
    })
}

/// Facing and flat finishing use one cutting rate for ordinary transfers.
/// Keep the authored rates separate from the ramp derived from the cutter.
/// Explicit per-pass rates require ordinary setting tracking.
pub(super) fn planar(
    op: PlanOperation<'_>,
    machine: f64,
    per_pass: bool,
    checked_rates: impl FnOnce() -> Result<(f64, f64, f64), super::NextPlanError>,
) -> Result<(MoveFeeds, f64, Option<TimingLog>), super::NextPlanError> {
    let rates = move |op: PlanOperation<'_>, cut, plunge, rpm| MoveFeeds {
        cut,
        lead: cut,
        plunge,
        ramp: entry_ramp_feed(op.calculated(), Some(rpm), plunge, cut, machine, 3.0),
        link: cut,
        retract: cut,
        rapid: None,
    };
    let resolve = move |op: PlanOperation<'_>| {
        let positive = |param: &Param<f64>| {
            let value = op
                .overrides()
                .get(param.key())
                .or_else(|| param.get_resolved(&op.params()))
                .or_else(|| param.get(op.calculated()));
            param.decode(value).filter(|v| *v > 0.0)
        };
        let rpm = positive(&SPINDLE_RPM)?;
        Some((rates(op, positive(&FEED)?, positive(&PLUNGE)?, rpm), rpm))
    };
    if !per_pass
        && op.stamping()
        && let Some((feeds, rpm)) = resolve(op.read_for_questions())
    {
        use MoveKind::{Cut, Lead, Link, Plunge, Ramp, Retract};
        op.stamp(
            &[Cut, Lead, Link, Retract],
            Arc::new(move |op| Some(resolve(op)?.0.cut)),
        );
        // The linker raises proved air links to machine feed. A link
        // that could not be proved keeps the ordinary cutting rate.
        if feeds.link < machine {
            op.stamp(
                &[Link],
                Arc::new(move |op| Some(machine.max(resolve(op)?.0.link))),
            );
        }
        op.stamp(&[Plunge], Arc::new(move |op| Some(resolve(op)?.0.plunge)));
        op.stamp(&[Ramp], Arc::new(move |op| Some(resolve(op)?.0.ramp)));
        op.stamp_spindle_speed(Arc::new(move |op| Some(resolve(op)?.1)));
        let log = TimingLog::new(feeds);
        let checks = log.clone();
        op.ask(Arc::new(move |op| {
            resolve(op).is_some_and(|(feeds, _)| checks.holds(feeds))
        }));
        return Ok((feeds, rpm, Some(log)));
    }
    // Keep the strategy-specific validation and diagnostics.
    let (feed, plunge, rpm) = checked_rates()?;
    Ok((rates(op, feed, plunge, rpm), rpm, None))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn shallow_ramps_take_half_the_slot_feed_within_the_axial_limit() {
        let cut = json!({"slotting_feed_mm_min": 3000.0, "slotting_spindle_rpm": 10000.0});
        // 3 degrees: half the slot feed, the axial limit 276/sin 3° is higher.
        assert_eq!(
            entry_ramp_feed(&cut, Some(10000.0), 276.0, 5000.0, 5000.0, 3.0),
            1500.0
        );
        // 8 degrees: the axial rate holds at the plunge feed.
        let steep = entry_ramp_feed(&cut, Some(10000.0), 200.0, 5000.0, 5000.0, 8.0);
        assert!((steep - 200.0 / chipwise_trig::sin(8.0_f64.to_radians())).abs() < 1e-9);
        // A slower spindle scales the slot feed down.
        assert_eq!(
            entry_ramp_feed(&cut, Some(5000.0), 276.0, 5000.0, 5000.0, 3.0),
            750.0
        );
        // Never above the cutting feed or below the plunge feed.
        assert_eq!(
            entry_ramp_feed(&cut, Some(10000.0), 276.0, 900.0, 5000.0, 3.0),
            900.0
        );
        assert_eq!(
            entry_ramp_feed(&json!({}), Some(10000.0), 276.0, 5000.0, 5000.0, 3.0),
            276.0
        );
    }
}
