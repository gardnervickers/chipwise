use super::{
    CutReadouts, FeedsError, OperationFeeds, POWER_FRACTION, positive, power_explanation,
    reserve_power,
};
use chipwise_feeds::{
    CoolantMode, MachineProfile, ProfileSnapshot, Range, TappingOptions, TappingResult,
    ThreadMillOptions, calculate_tapping, calculate_thread_milling, coolant_effect,
};
use std::f64::consts::TAU;

fn tap_power(result: &TappingResult) -> f64 {
    result.torque_nm * result.rpm * TAU / 60_000.0
}

pub(super) fn tapping(
    snapshot: &ProfileSnapshot,
    pitch_mm: f64,
    tap_drill_mm: Option<f64>,
    coolant: CoolantMode,
) -> Result<OperationFeeds, FeedsError> {
    positive(pitch_mm, "Tap pitch must be positive and finite")?;
    if let Some(pilot) = tap_drill_mm {
        positive(pilot, "Tap pilot diameter must be positive and finite")?;
    }
    let ProfileSnapshot {
        machine,
        material,
        tool,
        ..
    } = snapshot;
    let effect = coolant_effect(&material.name, &tool.tool_material, coolant);
    let mut options = TappingOptions {
        nominal_diameter_mm: tool.diameter_mm,
        pitch_mm,
        tap_drill_mm,
        metric_v_thread: true,
        tap_flutes: tool.flutes,
        chamfer_threads: 3.0,
        rpm_cap: (material.name == "aluminum").then_some(800.0),
        surface_speed: (material.name == "titanium").then_some(Range {
            minimum: 10.0 * 0.3048,
            maximum: 25.0 * 0.3048,
        }),
        speed_fraction: 0.0,
    };
    let baseline = calculate_tapping(machine, material, &options)?;
    let mut result = if effect.speed_scale == 1.0 {
        baseline
    } else {
        options.surface_speed = Some(
            baseline
                .surface_speed_range_m_min
                .scaled(effect.speed_scale),
        );
        calculate_tapping(machine, material, &options)?
    };
    let power_limit = |result: &TappingResult| {
        machine
            .speed_ranges
            .iter()
            .find(|range| result.spindle_range.as_ref() == Some(&range.name))
            .and_then(|range| range.spindle_power_kw)
            .unwrap_or(machine.spindle_power_kw)
            .min(machine.spindle_power_kw)
            * machine.power_scale.min(POWER_FRACTION)
    };
    let power = tap_power(&result);
    let budget = power_limit(&result);
    let limited = power > budget;
    let rpm = (result.rpm * if limited { budget / power } else { 1.0 })
        .floor()
        .max(machine.min_rpm.ceil());
    if rpm != result.rpm && rpm <= machine.max_rpm {
        let fixed_speed = MachineProfile {
            min_rpm: rpm,
            max_rpm: rpm,
            ..machine.clone()
        };
        let mut actual = calculate_tapping(&fixed_speed, material, &options)?;
        actual.warnings = result.warnings;
        result = actual;
    }
    let power = tap_power(&result);
    let budget = power_limit(&result);
    if power > budget * (1.0 + 1e-7) {
        result
            .violations
            .insert("power_max".into(), power / budget - 1.0);
        result.valid = false;
    }
    if !result.valid {
        return Err(chipwise_feeds::FeedsError::no_valid_cut(
            format!("No feasible tapping cut: {:?}", result.violations),
            None,
        )
        .into());
    }
    let mut explanations = effect.explanations;
    let mut limiting_constraints: Vec<_> = result.violations.into_keys().collect();
    if limited {
        let hint = power_explanation(power);
        result.warnings.push(hint.text.clone());
        explanations.push(hint);
        limiting_constraints.push("power_max".into());
    }
    Ok(OperationFeeds {
        spindle_rpm: result.rpm,
        cutting_feed_mm_min: result.feed_mm_min,
        doc_mm: None,
        woc_mm: None,
        stepover_mm: None,
        thread_radial_passes: None,
        thread_feed: None,
        readouts: CutReadouts {
            chipload_mm: result.pitch_mm,
            surface_speed_m_min: result.surface_speed_m_min,
            mrr_cm3_min: None,
            power_kw: power,
            power_percent: 100.0 * power / machine.spindle_power_kw,
            torque_nm: result.torque_nm,
            available_torque_nm: Some(result.available_torque_nm),
        },
        limiting_constraints,
        explanations,
        warnings: result.warnings,
        model: None,
        entry_feed_mm_min: result.feed_mm_min,
        pitch_mm: Some(pitch_mm),
    })
}

pub(super) fn thread_milling(
    snapshot: &ProfileSnapshot,
    major_diameter_mm: f64,
    pitch_mm: f64,
    internal: bool,
    coolant: CoolantMode,
) -> Result<OperationFeeds, FeedsError> {
    let mut snapshot = snapshot.clone();
    let effect = coolant_effect(
        &snapshot.material.name,
        &snapshot.tool.tool_material,
        coolant,
    );
    snapshot.machine.surface_speed_scale *= effect.speed_scale;
    snapshot.machine.chipload_scale *= effect.chipload_scale;
    reserve_power(&mut snapshot.machine);
    let mut result = calculate_thread_milling(
        &snapshot,
        &ThreadMillOptions {
            major_diameter_mm,
            pitch_mm,
            internal,
            engaged_length_mm: snapshot.tool.flute_length_mm,
            max_radial_passes: 4,
            surface_speed: None,
            chipload: None,
            max_cutting_force_n: None,
        },
    )?;
    if !result.valid {
        return Err(chipwise_feeds::FeedsError::no_valid_cut(
            format!("No feasible thread milling cut: {:?}", result.violations),
            None,
        )
        .into());
    }
    let mut explanations = effect.explanations;
    if result
        .constraint_utilization
        .get("power")
        .is_some_and(|fraction| *fraction >= 0.95)
    {
        let hint = power_explanation(result.power_kw);
        result.warnings.push(hint.text.clone());
        explanations.push(hint);
    }
    let limiting_constraints = result
        .constraint_utilization
        .iter()
        .filter(|(_, fraction)| **fraction >= 0.95)
        .map(|(key, _)| key.clone())
        .collect();
    let thread = super::super::ThreadFeed {
        major_diameter_mm,
        cutter_diameter_mm: snapshot.tool.diameter_mm,
        pitch_mm,
        internal,
    };
    let feed = thread.nominal(result.contour_feed_mm_min, snapshot.machine.max_feed_mm_min)?;
    Ok(OperationFeeds {
        spindle_rpm: result.rpm,
        cutting_feed_mm_min: feed,
        doc_mm: snapshot.tool.flute_length_mm,
        woc_mm: Some(result.equivalent_woc_mm),
        stepover_mm: None,
        thread_radial_passes: Some(result.radial_passes),
        thread_feed: Some(thread),
        readouts: CutReadouts {
            chipload_mm: result.feed_per_tooth_mm,
            surface_speed_m_min: result.surface_speed_m_min,
            mrr_cm3_min: Some(
                result.equivalent_woc_mm
                    * snapshot.tool.flute_length_mm.unwrap_or(0.0)
                    * result.contour_feed_mm_min
                    / 1000.0,
            ),
            power_kw: result.power_kw,
            power_percent: 100.0 * result.power_kw / snapshot.machine.spindle_power_kw,
            torque_nm: result.torque_nm,
            available_torque_nm: None,
        },
        limiting_constraints,
        explanations,
        warnings: result.warnings,
        model: None,
        entry_feed_mm_min: feed,
        pitch_mm: None,
    })
}
