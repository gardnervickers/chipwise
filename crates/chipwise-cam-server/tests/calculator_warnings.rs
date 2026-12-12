//! Ratchet: the feeds calculator's messages reach the workbench (toolpath
//! inspector, Issues list, setup sheet) as warnings only as typed causes
//! whose code is an entry of `src/presentation/calculator-warnings.allow.json`,
//! the short list of real problems, each with its reason. Advice and how a
//! number was worked out are not warnings (Gardner, 2026-12-09: "What are
//! these stupid warnings"), whatever their words. A new entry needs a real,
//! actionable problem; the list may not grow past `MOST`.

#[allow(dead_code)]
#[path = "../src/presentation/calculator_notes.rs"]
mod calculator_notes;

use calculator_notes::{causes, declined, is_problem, problems, spindle, warnings};
use chipwise_feeds::{Cause, CauseCode};
use serde_json::json;

/// The most real problems the calculator may raise as warnings.
const MOST: usize = 2;

/// Every code, so that a new one has to be placed here.
fn every_code() -> [CauseCode; 4] {
    use CauseCode::*;
    let all = [ThinChip, Deflection, SpindleTopSpeed, SpindleSlowed];
    for code in all {
        match code {
            ThinChip | Deflection | SpindleTopSpeed | SpindleSlowed => {}
        }
    }
    all
}

#[test]
fn the_allowlist_is_short_and_says_why_each_is_a_problem() {
    let list = problems();
    assert!(
        list.len() <= MOST,
        "{} calculator causes are warnings; at most {MOST} may be",
        list.len()
    );
    for (i, problem) in list.iter().enumerate() {
        let reason = problem.reason.trim();
        assert!(
            !reason.is_empty() && !reason.contains('\n'),
            "{:?} needs a one-line reason",
            problem.code
        );
        assert!(
            list[..i].iter().all(|other| other.code != problem.code),
            "{:?} is listed twice",
            problem.code
        );
        // The spindle's causes are the machine's, said once per tool.
        assert!(!spindle(problem.code), "{:?}", problem.code);
    }
}

#[test]
fn each_code_is_a_warning_the_machines_or_neither() {
    let placed: Vec<_> = every_code()
        .into_iter()
        .map(|code| (code, is_problem(code), spindle(code)))
        .collect();
    use CauseCode::*;
    assert_eq!(
        placed,
        [
            (ThinChip, true, false),
            (Deflection, true, false),
            (SpindleTopSpeed, false, true),
            (SpindleSlowed, false, true),
        ]
    );
}

fn cause(code: &str, observed: f64, limit: f64, text: &str) -> Cause {
    let unit = if code.starts_with("feeds.spindle") {
        "m/min"
    } else {
        "mm"
    };
    serde_json::from_value(json!({"code":code, "observed":observed, "limit":limit,
        "unit":unit, "text":text}))
    .unwrap()
}

const DEFLECTS: &str = "The tool deflects about 0.040 mm, 2.0x its 0.020 mm limit. Leave at least that much stock for finishing, and reduce stepdown or engagement if the tool chatters.";
const RUBS: &str = "Actual maximum chip thickness 0.0084 mm is below the chipload range minimum 0.0748 mm at this stepover; the cutter may rub. Enable radial chip thinning, increase stepover, or confirm CAM corrects the feed.";
const TOP_SPEED: &str = "Spindle maximum 10350 rpm limits cutting speed to 81.3 m/min, below the profile minimum of 400.1 m/min.";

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
    // A problem's own words, carried as a note without its cause.
    DEFLECTS,
    RUBS,
    TOP_SPEED,
];

#[test]
fn advice_and_explanations_are_not_warnings() {
    assert!(warnings(ADVICE.iter().copied(), &[], false).is_empty());
}

/// A calculation that gave feeds shows its deflection and thin chip, by
/// code whatever their words, and neither advice nor the spindle's causes.
#[test]
fn the_listed_causes_are_warnings_by_code() {
    let listed = [
        cause("feeds.deflection", 0.04, 0.02, "Reworded bend."),
        cause("feeds.thin_chip", 0.0084, 0.0748, "Reworded chip."),
        // Read as a deflection, but typed as the spindle's.
        cause("feeds.spindle_top_speed", 81.3, 400.1, DEFLECTS),
        cause("feeds.spindle_slowed", 60.0, 81.3, RUBS),
    ];
    assert_eq!(
        warnings(ADVICE.iter().copied(), &listed, false),
        ["Reworded bend.", "Reworded chip."]
    );
}

/// A calculation that gave no feeds says why in all its messages, still
/// without the spindle's; one that gave feeds does not need its notes.
#[test]
fn a_calculation_without_feeds_is_declined() {
    let failed = json!({"notes":["Stickout 12 mm cannot reach the floor."],
        "causes":[{"code":"feeds.spindle_top_speed","observed":81.3,"limit":400.1,
            "unit":"m/min","spindle_max_rpm":10350.0,"text":TOP_SPEED},
            {"code":"feeds.thin_chip","observed":0.002,"limit":0.01,"unit":"mm","text":RUBS}]});
    assert!(declined(&failed));
    let typed = causes(&failed);
    assert_eq!(typed[0].spindle_max_rpm, Some(10350.0));
    assert_eq!(
        warnings(["Stickout 12 mm cannot reach the floor."], &typed, true),
        ["Stickout 12 mm cannot reach the floor.", RUBS]
    );
    assert!(declined(
        &json!({"notes":["No compatible cutter."], "tool":null})
    ));
    assert!(!declined(
        &json!({"feed_mm_min":900.0, "spindle_rpm":10000.0, "notes":[]})
    ));
}
