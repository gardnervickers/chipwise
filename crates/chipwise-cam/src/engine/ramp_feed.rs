//! Default entry rates. Only confirmed shallow ramps may accelerate above
//! the source plunge rate. Slot, cutting and machine ceilings always apply.

use super::spec::params::{
    RAMP_CAPABLE, SLOTTING_FEED, SLOTTING_SPINDLE_RPM, SPINDLE_RPM, SettingSource,
};
use chipwise_feeds::ramp_feed::{
    SHALLOW_RAMP_FEED_FRACTION, ShallowRampInput, estimate_shallow_ramp_feed,
};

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
    let ceiling = machine_feed.min(feed);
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
        return plunge.min(ceiling);
    };
    let reference = slot * (rpm / slot_rpm).min(1.0);
    let fallback = plunge
        .min(ceiling)
        .min(reference * SHALLOW_RAMP_FEED_FRACTION);
    estimate_shallow_ramp_feed(&ShallowRampInput {
        slotting_feed_mm_min: reference,
        ramp_capable: RAMP_CAPABLE.decode(RAMP_CAPABLE.get(cut)),
        axial_feed_ceiling_mm_min: plunge,
        ramp_angle_deg: angle_deg,
        machine_feed_ceiling_mm_min: machine_feed,
        tool_feed_ceiling_mm_min: Some(feed),
        tool_max_ramp_angle_deg: None,
    })
    .map_or(fallback, |ramp| ramp.path_feed_mm_min)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn shallow_ramps_take_half_the_slot_feed_within_the_axial_limit() {
        let cut = json!({"ramp_capable":true,"slotting_feed_mm_min": 3000.0, "slotting_spindle_rpm": 10000.0});
        // 3 degrees: half the slot feed, the axial limit 276/sin 3° is higher.
        assert_eq!(
            entry_ramp_feed(&cut, Some(10000.0), 276.0, 5000.0, 5000.0, 3.0),
            1500.0
        );
        // A steep entry or an unknown tool cannot use the shallow estimate.
        assert_eq!(
            entry_ramp_feed(&cut, None, 200.0, 5000.0, 5000.0, 8.0),
            200.0
        );
        let unknown = json!({"slotting_feed_mm_min":3000.0,"slotting_spindle_rpm":10000.0});
        assert_eq!(
            entry_ramp_feed(&unknown, None, 200.0, 5000.0, 5000.0, 3.0),
            200.0
        );
        // A slower spindle scales the slot feed down.
        assert_eq!(
            entry_ramp_feed(&cut, Some(5000.0), 276.0, 5000.0, 5000.0, 3.0),
            750.0
        );
        // Never above the cutting feed even with a higher slot allowance.
        assert_eq!(
            entry_ramp_feed(&cut, Some(10000.0), 276.0, 900.0, 5000.0, 3.0),
            900.0
        );
        assert_eq!(
            entry_ramp_feed(&json!({}), Some(10000.0), 276.0, 5000.0, 5000.0, 3.0),
            276.0
        );
    }

    #[test]
    fn plunge_cannot_raise_the_slot_or_machine_ceiling() {
        let cut = json!({"slotting_feed_mm_min": 3000.0, "slotting_spindle_rpm": 10000.0});
        assert_eq!(
            entry_ramp_feed(&cut, Some(1000.0), 276.0, 5000.0, 5000.0, 3.0),
            150.0
        );
        assert_eq!(
            entry_ramp_feed(&cut, None, 276.0, 5000.0, 100.0, 3.0),
            100.0
        );
        assert_eq!(
            entry_ramp_feed(&json!({}), None, 276.0, 90.0, 100.0, 3.0),
            90.0
        );
    }
}
