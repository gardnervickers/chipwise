//! Ratchet: the feeds calculator's messages reach the workbench (toolpath
//! inspector, Issues list, setup sheet) as warnings only when they start
//! with an entry of `src/presentation/calculator-warnings.allow.json`, the
//! short list of real problems, each with its reason. Advice and how a number
//! was worked out are not warnings (Gardner, 2026-12-09: "What are these
//! stupid warnings"). A new entry needs a real, actionable problem; the list
//! may not grow past `MOST`.

#[allow(dead_code)]
#[path = "../src/presentation/calculator_notes.rs"]
mod calculator_notes;

use calculator_notes::{declined, is_problem, problems};
use serde_json::json;

/// The most real problems the calculator may raise as warnings.
const MOST: usize = 2;

#[test]
fn the_allowlist_is_short_and_says_why_each_is_a_problem() {
    let list = problems();
    assert!(
        list.len() <= MOST,
        "{} calculator messages are warnings; at most {MOST} may be",
        list.len()
    );
    for (i, problem) in list.iter().enumerate() {
        assert!(!problem.prefix.trim().is_empty(), "entry {i} has no prefix");
        let reason = problem.reason.trim();
        assert!(
            !reason.is_empty() && !reason.contains('\n'),
            "{:?} needs a one-line reason",
            problem.prefix
        );
        assert!(
            list[..i].iter().all(|other| other.prefix != problem.prefix),
            "{:?} is listed twice",
            problem.prefix
        );
    }
}

/// Every advice or explanatory message known today, by where it comes from.
/// None of them is a warning.
const ADVICE: &[&str] = &[
    // The two the owner quoted: crates/chipwise-feeds/src/tables/coolant_effects.json
    // and crates/chipwise-cam/src/cutting.rs.
    "Aluminum chips can weld to the edge or be cut again. Use air blast to clear chips or mist for added lubrication.",
    "The bore feed accounts for its smallest tool-center orbit (5.000 mm diameter).",
    // The rest of the coolant table's notes.
    "Flood is preferred for titanium because mist may carry away less heat.",
    "Dry titanium cutting is not recommended. Air clears chips but removes less heat than flood.",
    "Dry titanium cutting is not recommended. Heat concentrates at the cutting edge. Use flood where the cutter and process allow it.",
    "Air clears warm chips from acetal. Compatible flood coolant is also suitable.",
    "Air blast helps remove warm chips before they melt onto the cutter or part.",
    "Dry cutting is normal for cast iron. Capture the dust at the source.",
    "Use dust extraction because air blast can spread cast iron dust.",
    "Dry steel cutting concentrates heat at the edge. Follow cutter guidance for wet or dry conditions.",
    "Heat and rubbing can work-harden stainless steel. Keep the cutting edge engaged and follow the cutter's coolant recommendation.",
    "The coolant table has no row for acetal and hss. Baseline factors apply.",
    // How the CAM worked a number out: crates/chipwise-cam/src/cutting.rs,
    // job.rs, operation_settings.rs.
    "Roughing feed models full-width engagement when the first pass opens material.",
    "Stepover 3.00 mm is above the recommended 2.20 mm for this cut.",
    "This cut is limited by machine power. The planner reserves at least 15% of rated spindle power.",
    "Calculator limits: feed, power, torque",
    "Kept em6 for the Ra target. Cutter selection follows the geometry and finish strategy.",
    "Spring passes retrace the finished surface at 0.0000 mm nominal chip thickness and may rub or heat the plastic.",
    // The calculator's own explanations and advice: crates/chipwise-feeds/src.
    "At 1500 mm/s^2 the machine holds 2400 mm/min only on arcs of radius >= 9.6 mm; tighter corners and adaptive arcs will run slower than programmed.",
    "Generic cutting-speed starting values; tool-specific data or an optional override takes precedence.",
    "Facing speed uses generic material/tool-material milling data; insert grade and geometry are not modeled.",
    "Spot drilling uses a generic drill-speed baseline; engaged tip diameter is not modeled.",
    "Drilling speed uses a broad plastics baseline; grade and heat removal are not modeled.",
    "Generic carbide cast-iron speed uses the malleable-cast table group; actual grade is not resolved.",
    "Spindle/RPM cap limits speed below the generic starting range; using the reachable maximum.",
    "Spindle speed is capped using the modeled contact diameter at the maximum permitted depth.",
    "Spindle maximum 10350 rpm lowers the profile's upper cutting speed bound from 500.0 to 400.0 m/min.",
    "Hole depth 4.0xD: speed x0.85, feed x0.80 (deep-hole table; explicit inputs are not derated). Use a peck cycle and clear chips.",
    "Hole depth 4.0xD: process defaults use speed x0.85, feed x0.80; the load slider does not lower these resolved floors.",
    "Drill opens a 3 mm pilot hole: torque and thrust are for the ring outside it, 64% of the solid hole's torque at the same feed.",
    "Drill feed 0.020 mm/rev is below the 0.050 mm/rev its feed data starts at, to keep within the spindle's torque (1.20 of 1.20 N m). Each lip still takes at least a 0.005 mm chip.",
    "Drilling speed is held at the table's low bound of 9.00 m/min: slower, the drill rubs and work-hardens stainless steel.",
    "Drilling speed table unavailable (no row); using the milling profile range.",
    "The calculated tap speed is 300 rpm. The machine minimum sets 500 rpm.",
    "Spindle limit is below the tap speed range; tapping slower is safe.",
    "Spindle maximum is below the reaming speed range; reaming slower is safe.",
    "Rigid tapping or a tension/compression holder is assumed; feed must equal pitch x rpm exactly.",
    "Stock per side 0.300 mm is outside the usual reaming allowance of roughly 0.1-0.2 mm.",
    "Feed is converted to the tool-centre path; confirm whether your CAM/controller expects centre or contour feed.",
];

#[test]
fn advice_and_explanations_are_not_warnings() {
    for note in ADVICE {
        assert!(!is_problem(note), "advice shown as a warning: {note}");
    }
}

#[test]
fn the_listed_problems_are_warnings() {
    for note in [
        "The tool deflects about 0.040 mm, 2.0x its 0.020 mm limit. Leave at least that much stock for finishing, and reduce stepdown or engagement if the tool chatters.",
        "Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub. Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed.",
    ] {
        assert!(is_problem(note), "{note}");
    }
}

/// A calculation that gave no feeds says why in its messages; one that gave
/// feeds does not need its explanations.
#[test]
fn a_calculation_without_feeds_is_declined() {
    assert!(declined(
        &json!({"notes":["Stickout 12 mm cannot reach the floor."]})
    ));
    assert!(declined(
        &json!({"notes":["No compatible cutter."], "tool":null})
    ));
    assert!(!declined(
        &json!({"feed_mm_min":900.0, "spindle_rpm":10000.0, "notes":[]})
    ));
}
