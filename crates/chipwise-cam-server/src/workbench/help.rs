//! Illustrated workbench explanations. Keys belong to the operation spec.
//! Figures name reusable sketches of motion or geometry, never a strategy.
//! Changing an explanation cannot change a job, default or planning policy.

use chipwise_cam::spec::{Setting, adaptive, heights::Slot, settings::*};
use serde_json::{Value, json};

struct Card(&'static str, &'static str, &'static str);

impl Card {
    fn value(&self) -> Value {
        let Self(title, figure, text) = self;
        let mut value = json!({"title": title, "text": text});
        if !figure.is_empty() {
            value["figure"] = json!(figure);
        }
        value
    }
}

const PECK_STEPS: Card = Card(
    "Decreasing pecks",
    "peckMoves",
    "Choose G73 or G83. Starting at the feed plane, reduce each new peck by this amount until it reaches Minimum peck. For example, start at 4 mm, reduce by 1 mm and stop at 2 mm for steps of 4, 3, 2, 2… The final step can be shorter. Leave reduction blank for fixed pecks.",
);
const BREAKTHROUGH_RATE: Card = Card(
    "Feed near the exit",
    "drillPoint",
    "Set both the length and feed for the last part of tip travel, measured back from final tip depth. Include the point and extra travel in the length if the change should start before the tip exits. The length must fit below every mouth. Breakthrough in Heights sets extra travel separately. Use a cycle without dwell.",
);
const SLOPES: Card = Card(
    "Surface slope",
    "slopeRange",
    "A floor is 0° and a vertical wall is 90° in the cutting frame. Raise the minimum to skip flatter areas. Lower the maximum to skip steeper areas.",
);
const ROWS: Card = Card(
    "Row direction",
    "rowPaths",
    "One-way cuts each row in the same direction and returns for the next. Alternating rows reverse the cutting stroke to shorten the return.",
);
const THREAD: Card = Card(
    "Thread dimensions",
    "threadSection",
    "Major diameter spans the roots in a bore or the crests on a boss. The selected boss sets the major diameter. Enter the pitch in millimetres per turn.",
);
const SLOT_END: Card = Card(
    "Where the guide ends",
    "slotEnds",
    "The dot marks the guide endpoint. Round centres the end cap there. Square stops at a wall there and leaves tool-radius corners. Open continues out to the stock edge.",
);
const TIP: Card = Card(
    "Drill point and full diameter",
    "drillPoint",
    "The tip goes deeper than the cylindrical part of the hole. The difference depends on the drill diameter and point angle.",
);
const BORE: Card = Card(
    "Modelled bore",
    "drillPoint",
    "The bore depth runs from the entry to the modelled end. Check the drill tip separately when the point extends below the full diameter.",
);
const REST_TOOL: Card = Card(
    "Reference tool",
    "cornerRest",
    "Diameter determines which inside corners a previous tool can reach from above. Corner radius describes the round on its cutting edge, seen from the side.",
);
const SPRING: Card = Card(
    "Spring passes",
    "repeatCut",
    "Repeat the final cut at the same size to take off material left by tool deflection. Each repeat adds cutting time.",
);
const TABS_PLAN: Card = Card(
    "Tab placement",
    "bridgePlan",
    "Number and distance apply to each selected contour. With At positions, only the contours you mark get tabs. Pick points on the part or enter X and Y in the operation frame.",
);
const TAB_HEIGHT_CARD: Card = Card(
    "Tab height",
    "bridgeHeight",
    "Height sets the thickness of the bridge, measured up from the stock bottom.",
);
const CENTERED_TAB_HEIGHT: Card = Card(
    "Total tab thickness",
    "centeredBridgeThickness",
    "Enter the full thickness across the stock center plane. A 2 mm tab extends 1 mm to each side of that plane.",
);
const TANGENT: Card = Card(
    "Open ends",
    "openEnds",
    "Continue straight along the tangent at each end of an open guide. This carries the cut past the ends without changing the guide itself.",
);
const LEAD_RADIUS: Card = Card(
    "Horizontal lead radius",
    "leadRadius",
    "A larger radius gives a gentler turn into or out of the cut and needs more room beside it. Zero removes the horizontal arc.",
);
const LEAD_SWEEP: Card = Card(
    "Arc sweep",
    "leadSweep",
    "The sweep sets how far the lead turns around its centre. A quarter turn is 90°. Increasing it wraps the arc farther around the same radius.",
);
const LEAD_LINE: Card = Card(
    "Straight lead length",
    "leadLine",
    "Add a straight segment before the entry arc or after the exit arc. Zero removes the straight segment.",
);
const LEAD_NORMAL: Card = Card(
    "Straight lead direction",
    "leadNormal",
    "The straight segment normally follows the tangent. Perpendicular turns it 90° at the join with the arc, or at the cut if there is no arc.",
);
const LEAD_Z: Card = Card(
    "Vertical lead radius",
    "leadRise",
    "Round the approach down to cutting depth or the lift out of the cut. This arc lies in a vertical plane, independent of the turn seen from above.",
);
const SECTOR_CARD: Card = Card(
    "Contact angles",
    "cylinderPaths",
    "Pick one complete outside cylinder. Zero faces the spindle at setup home. Angles increase by the right-hand rule about the positive table axis. From 350° to 10°, increasing covers 20° and decreasing covers 340°. Choose Full turn for a complete revolution. The limits apply to tangency. The tool centre and cutting edge can extend beyond them.",
);
const BAND_START_CARD: Card = Card(
    "Start of the band",
    "axisBand",
    "Choose the reference at the low end of the rotary axis. A positive start offset moves toward the other end and narrows the band.",
);
const BAND_END_CARD: Card = Card(
    "End of the band",
    "axisBand",
    "Choose the reference at the high end of the rotary axis. A positive end offset continues along the axis and widens the band.",
);

const COMMON: &[(&Setting, Card)] = &[
    (
        &SPINDLE_RPM,
        Card(
            "Spindle speed",
            "",
            "Revolutions per minute. At a fixed cutting feed, increasing spindle speed reduces the feed per tooth. A percentage scales the starting speed.",
        ),
    ),
    (
        &FEED,
        Card(
            "Programmed feed",
            "",
            "Distance the tool advances per minute. Enter a percentage such as 80% to scale the starting feed. The result is saved as a speed.",
        ),
    ),
    (
        &STICKOUT,
        Card(
            "Tool stickout",
            "toolReach",
            "Distance from the holder nose to the tip. Every operation using this tool in the setup shares the same mount. More stickout moves the holder back and increases deflection. Flute length stays the same.",
        ),
    ),
    (
        &STEPDOWN,
        Card(
            "Stepdown",
            "levelDrop",
            "Limit how far the tool steps down between cutting levels. The planner can use smaller drops to meet a floor or the final depth.",
        ),
    ),
    (
        &FINE_STEPDOWN,
        Card(
            "Fine step-up spacing",
            "fineStepUp",
            "Limit the vertical spacing of cuts that work back up from a main cut to trim stairs left on slopes. Blank uses 35% of the tool diameter. At or above Stepdown, there are no regular step-up cuts. Floors, accessible hole mouths and cuts that fit into narrowing pockets keep their own levels.",
        ),
    ),
    (
        &STEPOVER,
        Card(
            "Stepover",
            "rowSpacing",
            "Spacing between neighbouring tool centre paths. A smaller step gives more overlap and usually takes more passes.",
        ),
    ),
    (
        &STEPOVER_PCT,
        Card(
            "Stepover as a percentage",
            "rowSpacing",
            "Centre spacing divided by cutter diameter. A 3 mm step with a 6 mm cutter is 50%.",
        ),
    ),
    (
        &ENGAGEMENT,
        Card(
            "Radial engagement",
            "radialBite",
            "The maximum bite into fresh stock follows stepover unless you set a limit here or in the job. At 15%, a 6 mm tool takes at most 0.9 mm. Adaptive Roughing uses the smallest of this limit, stepover and half the tool diameter. The opening ramp is separate.",
        ),
    ),
    (
        &ADAPTIVE_TRAVERSAL,
        Card(
            "Roughing order",
            "levelOrder",
            "Level first clears from the top down. Depth first can cut past an open shelf or into a tapered pocket, then work back up. Compare plans both orders where possible and checks time and coverage.",
        ),
    ),
    (
        &LEAVE_WALLS,
        Card(
            "Wall allowance",
            "wallSkin",
            "Leave material on the side of the part for a later cut. The value is per wall. A pocket with 0.2 mm on each side is 0.4 mm narrower.",
        ),
    ),
    (
        &LEAVE_FLOORS,
        Card(
            "Floor allowance",
            "floorSkin",
            "Stop above the target floor by this amount to leave material for another cut. Wall allowance is separate.",
        ),
    ),
    (
        &RA,
        Card(
            "Surface finish Ra",
            "feedMarks",
            "Target average roughness in micrometres. The calculator limits feed per tooth for the tool and surface. Actual finish also depends on runout, rigidity and tool condition.",
        ),
    ),
    (
        &TOTAL_DEPTH,
        Card(
            "Facing depth",
            "faceDepth",
            "Limit the total removed from the stock top across all passes. The target face and its allowance can stop the cut sooner.",
        ),
    ),
    (
        &FACE_SKIM,
        Card(
            "Final skim",
            "finalLayer",
            "Reserve a thin last cut within the total facing depth. Its thickness cannot exceed the stepdown. Zero removes the separate skim.",
        ),
    ),
    (
        &FACE_SKIM_FEED,
        Card(
            "Final skim feed",
            "finalLayer",
            "Use this feed for the reserved last layer. The earlier layers keep their cutting feed.",
        ),
    ),
    (
        &ROUGHING_STEPDOWN,
        Card(
            "Roughing stepdown",
            "levelDrop",
            "Limit the drop between levels while clearing the profile. The finishing stroke has its own stepdown limit.",
        ),
    ),
    (
        &ROUGHING_STEPOVER,
        Card(
            "Roughing stepover",
            "rowSpacing",
            "Limit the distance between neighbouring roughing passes across the material beside the profile.",
        ),
    ),
    (
        &ROUGHING_FEED,
        Card(
            "Roughing feed",
            "",
            "Use this feed on the roughing cuts. The final contour uses the finish feed.",
        ),
    ),
    (
        &PLUNGE,
        Card(
            "Entry feed",
            "entrySpeed",
            "Travel speed on the descent. Where a separate ramp feed is shown, it controls sloping entries. A percentage here is a share of the cutting feed.",
        ),
    ),
    (
        &RAMP,
        Card(
            "Ramp feed",
            "rampGrade",
            "Travel speed along a sloping entry, independent of its angle. A percentage such as 50% sets it to that share of the cutting feed.",
        ),
    ),
    (
        &RAMP_ANGLE,
        Card(
            "Ramp angle",
            "rampGrade",
            "Measure the descent from a level pass. A shallower angle takes more horizontal travel to reach the same depth.",
        ),
    ),
    (
        &FLOOR_ENTRY,
        Card(
            "Floor entry",
            "rampDirection",
            "Both settings can enter from an open edge. Automatic can plunge into stock. Ramp needs room to descend on a slope, which can run back along a one-way row before the forward finishing stroke.",
        ),
    ),
    (&PATTERN, ROWS),
    (
        &MACHINE_OVER_OPENINGS,
        Card(
            "Machine over holes and pockets",
            "machineOverOpenings",
            "Continue the finish path over holes and pockets enclosed by selected machining faces. Pick the surrounding faces or add a Machine group. The toolpath checks the actual stock for clearance.",
        ),
    ),
    (
        &FLOOR_OPENINGS,
        Card(
            "Crossing openings",
            "floorOpenings",
            "Finish to edges lets the cutter center pass the rim while its flat bottom still touches the floor. Keep openings stops the center at the rim and can leave narrow strips. Bridge by width crosses qualifying openings at floor height. Bridge and cut inside also selects their lower floors.",
        ),
    ),
    (
        &CUT_OVER_HOLES,
        Card(
            "Maximum opening width",
            "floorOpenings",
            "An opening qualifies when the largest circle that fits inside it is no wider than this limit. The default follows the tool diameter. Set zero to keep openings.",
        ),
    ),
    (&LINKING, ROWS),
    (
        &PASS_ANGLE,
        Card(
            "Pass angle",
            "rowAngle",
            "Rotate the rows in the cutting plane. At 0° they run along local X. At 90° they run along local Y. The row angle and cutting direction are separate choices.",
        ),
    ),
    (
        &CUT_DIRECTION,
        Card(
            "Cut direction",
            "cutSense",
            "Viewed from the spindle with clockwise rotation. In climb cutting the tooth enters the material at the thick end of the chip. Conventional starts thin. The straight arrows show tool travel.",
        ),
    ),
    (
        &STAY_DOWN,
        Card(
            "Stay down within",
            "lowTransfer",
            "Limit how far the tool travels while staying low between cuts, including bends and short lifts. The tool can lift clear for longer transfers or to avoid material and fixtures.",
        ),
    ),
    (
        &LINK_ORDER,
        Card(
            "Pass order",
            "islandOrder",
            "Nearest first favours a nearby next cut to reduce travel. Pattern order keeps the order generated by the pattern, even across gaps.",
        ),
    ),
    (
        &CONTAINMENT,
        Card(
            "Tool-view XY limits",
            "windowLimit",
            "Keep the tool center in a rectangle viewed along the tool axis. A box fitted to the model follows the picked geometry as the tool direction changes.",
        ),
    ),
    (
        &AVOID,
        Card(
            "Avoid zones",
            "avoidIsland",
            "Keep the tool away from the marked region. Extra clearance widens the protected area around it.",
        ),
    ),
    (&BOUNDARY_CONTAINMENT, BOUNDARY_TOOL_HELP),
    (&BOUNDARY_OFFSET, BOUNDARY_OFFSET_HELP),
    (
        &PREPARED_START,
        Card(
            "Prepared start",
            "",
            "Pick the centre of a drilled or milled opening, or enter its part coordinates. Adaptive follows the tool axis to the first cutting level. The point sets the lateral position. If the approach is blocked, Adaptive reports why and uses automatic entry.",
        ),
    ),
    (
        &REQUIRE_PREPARED_START,
        Card(
            "Require this start",
            "",
            "Refuse the operation unless the cutter, shank and holder can enter here and reach the first cut. Prepare the opening first and allow for the drill point. Later entries stay automatic.",
        ),
    ),
    (
        &OUTSIDE_ONLY,
        Card(
            "Outside entry only",
            "openEntry",
            "Require an approach from outside the stock. A hole inside the stock outline does not count as outside. Enclosed regions can be left uncut.",
        ),
    ),
    (
        &RESERVE_HOLES,
        Card(
            "Reserve holes",
            "boreReserve",
            "Leave recognised holes along the tool axis for a later hole operation. Stock above the hole mouth can still be cleared.",
        ),
    ),
    (
        &BOUNDARY_CLEANUP,
        Card(
            "Boundary cleanup",
            "edgeLap",
            "Add a pass that follows the floor boundary to clean up the small cusps that rows can leave around the edge.",
        ),
    ),
    (
        &SIDE,
        Card(
            "Cutter side",
            "guideSide",
            "For an open guide, look along its arrow to find left and right. Reversing the guide swaps sides. A closed outline uses inside and outside. On the guide centres the tool on the line.",
        ),
    ),
    (&TANGENT_EXTENSION, TANGENT),
    (
        &STOCK_EXIT,
        Card(
            "Beyond stock bounds",
            "stockExit",
            "Extend both ends of every open contour until the tool center is at least this far beyond the setup blank’s bounding rectangle. Measured perpendicular to its edge after cutter compensation. Longer tangent extensions stay. Zero turns this off.",
        ),
    ),
    (
        &TANGENT_END_DIFFERENT,
        Card(
            "Separate end extension",
            "openEnds",
            "Use a different length at the end of the guide. The first extension then controls the start only.",
        ),
    ),
    (
        &TANGENT_END_EXTENSION,
        Card(
            "End extension",
            "openEnds",
            "Continue tangentially past the end of the open guide, leaving its start extension unchanged.",
        ),
    ),
    (
        &SLOT_GUIDE_MODE,
        Card(
            "Slot geometry",
            "slotSpan",
            "Pick a keyway outline, one directed centerline with a width, or both rims to measure the width. A closed guide leaves its island intact.",
        ),
    ),
    (
        &SLOT_WIDTH,
        Card(
            "Slot width",
            "slotSpan",
            "Full width across a slot drawn by its centreline. The guide splits the width equally between both sides.",
        ),
    ),
    (
        &LEAVE_ROOF,
        Card(
            "Leave under lip",
            "roofSkin",
            "Stock left on the underside of the lip. The top of the slot mill stays this far below the roof. Leave on floors controls the opposite face.",
        ),
    ),
    (&SLOT_START_END, SLOT_END),
    (&SLOT_FINISH_END, SLOT_END),
    (&SLOPE_MIN, SLOPES),
    (&SLOPE_MAX, SLOPES),
    (
        &CROSSOVER,
        Card(
            "Crossover",
            "slopeRange",
            "Match “Slope to” here with “Slope from” on Waterline. Use the same faces and axis. Parallel can extend up to this distance along connected steep facets. Spacing and access can leave less. Avoid faces are supported. Clear boundaries, height limits and filled openings. Zero turns this off.",
        ),
    ),
    (
        &REST_SLOPE,
        Card(
            "Steep slope threshold",
            "slopeRange",
            "Divide the remaining work by surface slope. Steep regions take level cuts and shallow regions take rows.",
        ),
    ),
    (
        &CROSSOVER_SLOPE,
        Card(
            "Crossover slope",
            "slopeRange",
            "Set the slope where the shallow and steep patterns meet. Slope increases from 0° on a floor to 90° on a wall.",
        ),
    ),
    (
        &SLOPE_OVERLAP,
        Card(
            "Slope overlap",
            "slopeRange",
            "Extend the two patterns across their crossover slope to blend the transition. This overlap is an angle.",
        ),
    ),
    (
        &OFFSET_PASSES,
        Card(
            "Offsets per side",
            "pencilLines",
            "Add neighbouring cuts on each side of the pencil line. Stepover sets their spacing.",
        ),
    ),
    (
        &REST_SOURCE,
        Card(
            "Rest machining",
            "cornerRest",
            "In-process stock uses material left by preceding cuts. A reference tool estimates where a previous cutter could not reach, such as the inside corner shown.",
        ),
    ),
    (&REFERENCE_DIAMETER, REST_TOOL),
    (&REFERENCE_CORNER_RADIUS, REST_TOOL),
    (
        &REFERENCE_ALLOWANCE,
        Card(
            "Reference allowance",
            "wallSkin",
            "Material the reference tool was meant to leave. This describes the previous cut. Stock to leave controls the new cut.",
        ),
    ),
    (
        &REST_OVERLAP,
        Card(
            "Rest overlap",
            "blendSpan",
            "Extend the cut past the edge of the remaining material to blend it into the previously cut area.",
        ),
    ),
    (
        &STOCK_TO_LEAVE,
        Card(
            "Stock to leave",
            "wallSkin",
            "Leave this much material on the target surface for a later pass. Set zero to finish to the model.",
        ),
    ),
    (&SPRING_PASSES, SPRING),
    (&LEAD_IN_RADIUS, LEAD_RADIUS),
    (&LEAD_OUT_RADIUS, LEAD_RADIUS),
    (&LEAD_IN_SWEEP, LEAD_SWEEP),
    (&LEAD_OUT_SWEEP, LEAD_SWEEP),
    (&LEAD_IN_LINE, LEAD_LINE),
    (&LEAD_OUT_LINE, LEAD_LINE),
    (&LEAD_IN_PERPENDICULAR, LEAD_NORMAL),
    (&LEAD_OUT_PERPENDICULAR, LEAD_NORMAL),
    (&LEAD_IN_VERTICAL, LEAD_Z),
    (&LEAD_OUT_VERTICAL, LEAD_Z),
    (
        &ALLOW_FINISH_RAMPS,
        Card(
            "Allow cutting ramps",
            "rampGrade",
            "Allow a separate ramp or helix through stock if a clear approach is unavailable. The angle applies to these moves. Curved leads and turns between rows can still cut.",
        ),
    ),
    (
        &FINISH_LEADS,
        Card(
            "Leads",
            "leadPair",
            "Automatic rolls onto and off the surface where space permits. Custom sets the shape at each end of a continuous run. None skips those leads. Connected rows share a turn.",
        ),
    ),
    (
        &FINISH_START,
        Card(
            "Preferred start",
            "",
            "Choose a point on the part to favor a nearby first stroke or loop start. The planner keeps cut direction, required order and coverage.",
        ),
    ),
    (
        &FINISH_END,
        Card(
            "Preferred end",
            "",
            "Choose a point on the part to favor a nearby last stroke or loop end. A single closed loop starts and ends at the same seam.",
        ),
    ),
    (
        &LEAD_OUT_DIFFERENT,
        Card(
            "Separate lead out",
            "leadPair",
            "The exit normally mirrors the entry settings. Choose a separate exit to give it its own arc, straight segment and vertical radius.",
        ),
    ),
    (
        &LEAD_OVERLAP,
        Card(
            "Finishing overlap",
            "seamLap",
            "On a closed path, continue along the contour past the start before leaving. The overlap cuts a short section twice at the join.",
        ),
    ),
    (
        &START_POINT,
        Card(
            "Start point",
            "seamLap",
            "Locate the join on a closed contour. A straight section away from corners gives the lead more room.",
        ),
    ),
    (
        &COMPENSATION,
        Card(
            "Cutter compensation",
            "wearOffset",
            "Computer places the tool centre using the programmed diameter. Wear adds a controller correction to the calculated path. The correction represents a small difference in size.",
        ),
    ),
    (
        &BREAKTHROUGH,
        Card(
            "Breakthrough",
            "throughDepth",
            "Extend the cut below the bottom of the stock to separate the profile. Check the space below the part for the fixture or backing.",
        ),
    ),
    (
        &TABS,
        Card(
            "Holding tabs",
            "bridgePlan",
            "Leave small bridges across the cut on a closed profile or a selected open chain.",
        ),
    ),
    (
        &TAB_PLANE,
        Card(
            "Tab plane",
            "bridgePlane",
            "Bottom height follows this plane unless you set it. Use Stock bottom for a through cut. For Stock center, cut the same profile from opposite sides with matching tool diameter and tab settings. Each cut leaves half the height. A negative Bottom height offset overlaps the cuts.",
        ),
    ),
    (&TAB_HEIGHT, TAB_HEIGHT_CARD),
    (&TAB_PLACEMENT, TABS_PLAN),
    (&TAB_COUNT, TABS_PLAN),
    (&TAB_SPACING, TABS_PLAN),
    (&TAB_POSITIONS, TABS_PLAN),
    (
        &PECK,
        Card(
            "Peck depth",
            "peckMoves",
            "First step from the feed plane. Choose G73 or G83 to vary the step or schedule full withdrawals. Custom schedules use individual moves in the program.",
        ),
    ),
    (&PECK_REDUCTION, PECK_STEPS),
    (&MINIMUM_PECK, PECK_STEPS),
    (
        &FULL_RETRACT_EVERY,
        Card(
            "Clear the flutes",
            "peckMoves",
            "Enter 3 to return to the feed plane after every third peck, using short chip-breaking lifts in between. Counting restarts at each hole. Zero or blank keeps the cycle choice, short lifts for G73 or full withdrawals for G83.",
        ),
    ),
    (&BREAKTHROUGH_BAND, BREAKTHROUGH_RATE),
    (&BREAKTHROUGH_FEED, BREAKTHROUGH_RATE),
    (
        &DWELL,
        Card(
            "Bottom dwell",
            "",
            "Pause at the bottom before withdrawing. The value is in seconds and applies to a cycle with a dwell.",
        ),
    ),
    (
        &BORE_FINISH_ALLOWANCE,
        Card(
            "Radial finish allowance",
            "finishRing",
            "Reserve this much per side for the final bore pass. Leave on walls controls how much remains after finishing.",
        ),
    ),
    (&THREAD_MAJOR, THREAD),
    (
        &THREAD_MINOR,
        Card(
            "External single-start thread",
            "externalThread",
            "Pick a complete boss at its crest diameter. Enter the diameter across the roots. Use a single-point cutter and leave axial room for runout. Replay checks the head envelope. Inspect the tooth form and fit separately.",
        ),
    ),
    (
        &THREAD_HAND,
        Card(
            "Thread hand",
            "threadTravel",
            "Viewed from the spindle, a rising right-hand helix turns counterclockwise. A rising left-hand helix turns clockwise. Reversing axial travel also reverses rotation.",
        ),
    ),
    (&PITCH, THREAD),
    (
        &THREAD_DIRECTION,
        Card(
            "Thread direction",
            "threadTravel",
            "Bottom-up starts at the deep end and rises. Top-down starts at the mouth and descends. This sets the direction of axial travel along the thread.",
        ),
    ),
    (
        &RADIAL_PASSES,
        Card(
            "Radial passes",
            "finishRing",
            "Each pass cuts deeper, outward in a bore or inward on a boss. A spring pass repeats the last size without adding radial depth.",
        ),
    ),
    (
        &CHAMFER_WIDTH,
        Card(
            "Chamfer width",
            "bevelWidth",
            "Measure across the flat face from the original edge to the start of the bevel. The distance along the sloping face is longer.",
        ),
    ),
    (
        &TRACE_DEPTH_FROM,
        Card(
            "Trace depth reference",
            "traceDatum",
            "Picked edge uses the guide height. Stock top uses a common level. Project onto faces follows the selected surfaces, looking down the tool axis. Set the axial tip depth in Heights. Line width can vary with slope. Projected ramps descend relative to the surface profile. Downhill travel increases the actual Z slope.",
        ),
    ),
    (
        &TRACE_DEPTH,
        Card(
            "Trace depth",
            "traceDatum",
            "Set how far the tool tip follows below the chosen reference. Stepdown limits the descent per pass.",
        ),
    ),
    (&ROTARY_EXTENT, SECTOR_CARD),
    (&SECTOR_START, SECTOR_CARD),
    (&SECTOR_END, SECTOR_CARD),
    (&SECTOR_SENSE, SECTOR_CARD),
    (
        &ROTARY_LAYOUT,
        Card(
            "Rotary passes",
            "cylinderPaths",
            "Around cuts arcs across a sector and a continuous helix on a full turn. Along cuts parallel lines and indexes between them. Sector direction sets the first arc or the order of the lines.",
        ),
    ),
    (&BAND_START_FROM, BAND_START_CARD),
    (&BAND_START, BAND_START_CARD),
    (&BAND_END_FROM, BAND_END_CARD),
    (&BAND_END, BAND_END_CARD),
    (
        &CONTACT_OFFSET,
        Card(
            "Contact offset",
            "ballShift",
            "Move the tool axis sideways to cut away from the centre of the ball. The offset must stay within the cutter radius.",
        ),
    ),
    (&DRILL_TIP_Z, TIP),
    (&FULL_DIAMETER_DEPTH, TIP),
    (&DRILL_DEPTH, TIP),
    (&MODEL_BORE_DEPTH, BORE),
    (&MODEL_BORE_END_Z, BORE),
];

// The same setting can name different physical quantities. Bind these
// explanations here, where the workbench aliases and variants are known.
const PER_KIND: &[(&[&str], &Setting, Card)] = &[
    (
        &[adaptive::KIND],
        &LEAVE_FLOORS,
        Card(
            "Floor allowance",
            "floorSkin",
            "Leave this thickness above the finished floor. A smaller allowance than the previous cut can recut the entire floor, even when you only want to clear corners.",
        ),
    ),
    (
        &[adaptive::KIND],
        &STEPOVER,
        Card(
            "Roughing stepover",
            "rowSpacing",
            "Maximum spacing between neighbouring passes. With a 6 mm tool, 1.2 mm sets radial engagement to 20% unless you set a separate limit. The planner can space passes closer to fit the stock or turn a corner.",
        ),
    ),
    (
        &["waterline"],
        &STEPOVER,
        Card(
            "Flat-area stepover",
            "rowSpacing",
            "Spacing across flat areas. Stepdown sets the vertical separation of the waterline cuts on steeper walls.",
        ),
    ),
    (
        &["bore", "counterbore"],
        &STEPDOWN,
        Card(
            "Helix pitch",
            "turnDrop",
            "Distance down the bore in one complete turn of the helical cut. A smaller step needs more revolutions to reach the same depth.",
        ),
    ),
    (
        &["wrapped_trace", "wrapped_pocket", "rotary_rough"],
        &STEPDOWN,
        Card(
            "Radial stepdown",
            "radialDrop",
            "Limit the change in radius between successive depths as the cutter works towards the rotary axis.",
        ),
    ),
    (
        &["wrapped_pocket"],
        &LEAVE_FLOORS,
        Card(
            "Wrapped floor allowance",
            "floorSkin",
            "Leave this much material on each selected floor. The radius increases by this amount and each selected rounded end rises along its own normal. The side walls stay in place.",
        ),
    ),
    (
        &["wrapped_trace"],
        &TRACE_DEPTH,
        Card(
            "Wrapped trace depth",
            "radialDrop",
            "Depth of the trace into the cylindrical surface, measured radially towards the axis.",
        ),
    ),
    (
        &["swarf"],
        &STEPDOWN,
        Card(
            "Axial step",
            "sidePass",
            "Limit the step between passes along the tool axis. The side of the cutter follows the wall.",
        ),
    ),
    (
        &["rotary_finish", "rotary_rough", "wrapped_pocket"],
        &STEPOVER,
        Card(
            "Rotary stepover",
            "cylinderPaths",
            "Set the spacing between neighbouring passes on the rotary surface. Across the circumference this is a distance along the arc.",
        ),
    ),
    (
        &["rotary_finish"],
        &LINKING,
        Card(
            "Rotary travel",
            "rowPaths",
            "One-way repeats the cutting direction. Zig-zag reverses successive arcs or lines. A full-turn helix always winds one way.",
        ),
    ),
    (
        &["flatFinish"],
        &PATTERN,
        Card(
            "Floor pattern",
            "floorPaths",
            "Rows cross the floor at a fixed angle. One-way keeps the stroke direction. Alternating rows reverse it. For a winding channel, try offsets to follow the bends and reduce re-entry.",
        ),
    ),
    (
        &["facing"],
        &CUT_DIRECTION,
        Card(
            "Facing direction",
            "cutSense",
            "Choose the direction of one-way cuts or the guard boundary. Alternating rows reverse direction. Straight arrows show tool travel with a clockwise spindle.",
        ),
    ),
    (
        &["flatFinish"],
        &CUT_DIRECTION,
        Card(
            "Finishing direction",
            "cutSense",
            "Sets the first cut and the boundary cleanup direction. Alternating rows still reverse. Straight arrows show tool travel with a clockwise spindle.",
        ),
    ),
    (
        &["flatFinish"],
        &LEAVE_WALLS,
        Card(
            "Leave on walls",
            "wallFoot",
            "Zero lets the cutter reach walls and islands. A positive distance leaves a strip along the wall. If 2D Contour also stops above the floor, a ridge can remain in the corner.",
        ),
    ),
    (
        &["contour"],
        &STARTING_STOCK,
        Card(
            "Starting radial allowance",
            "wallSkin",
            "Radial material per side left by the previous cut. The contour can remove it across multiple passes within the radial limit.",
        ),
    ),
    (
        &["contour"],
        &LEAVE_FLOORS,
        Card(
            "Floor clearance",
            "floorFoot",
            "Keep the tool tip this far above the floor. Zero finishes the wall to its base. A positive clearance can leave a ridge if Flat finish also leaves material on walls.",
        ),
    ),
    (
        &["facing"],
        &LEAVE_FLOORS,
        Card(
            "Top allowance",
            "floorSkin",
            "Keep a layer above the model face for a later operation. The final skim stops at the top of this layer.",
        ),
    ),
    (
        &["parallel", "steepShallow", "scallop"],
        &RA,
        Card(
            "Surface finish Ra",
            "cuspMarks",
            "Target average roughness in micrometres. The tool profile and target limit the spacing between passes. The ridges in this section are exaggerated.",
        ),
    ),
    (
        &["waterline"],
        &RA,
        Card(
            "Waterline finish Ra",
            "cuspMarks",
            "Target average roughness in micrometres. The tool profile and target limit the stepdown on the wall. The ridges between cuts are exaggerated.",
        ),
    ),
    (
        &["spot"],
        &CYCLE,
        Card(
            "Spotting cycle",
            "bottomPause",
            "G81 feeds down and retracts. G82 pauses at depth before retracting.",
        ),
    ),
    (
        &["reaming"],
        &CYCLE,
        Card(
            "Reaming cycle",
            "bottomPause",
            "G85 feeds in and out. G89 adds a pause at depth before feeding out.",
        ),
    ),
    (
        &["drill", "drilling", "peck"],
        &CYCLE,
        Card(
            "Drilling cycle",
            "peckMoves",
            "G81 drills in one stroke. G82 adds a dwell at depth. G83 lifts to the retract plane between pecks. G73 uses a shorter chip-breaking lift.",
        ),
    ),
];

const HEIGHT_HELP: &[(&str, Card)] = &[
    (
        "offset",
        Card(
            "Height offset",
            "heightDatum",
            "A positive offset lifts the level away from the work. A negative offset moves it into the work. On a cylinder, positive increases the radius.",
        ),
    ),
    (
        "retraction",
        Card(
            "Between passes",
            "lowTransfer",
            "Stay low seeks a short clear route between cuts. Up to retract lifts to the retract level between passes. Automatic uses the operation’s normal linking policy.",
        ),
    ),
];
const BOUNDARY_TOOL_HELP: Card = Card(
    "Tool containment",
    "cutterLimit",
    "Inside holds the cutter back by its radius. Center limits the cutter center to the line. Outside lets the tool overhang the line while still machining the interior. Exterior only machines on the other side.",
);
const BOUNDARY_OFFSET_HELP: Card = Card(
    "Additional offset",
    "limitOffset",
    "A positive offset moves the outline inward for Tool inside boundary and outward for the other modes. A negative offset reverses that direction.",
);
const BOUNDARY_HELP: &[(&str, Card)] = &[
    (
        "mode",
        Card(
            "Machining boundary",
            "windowLimit",
            "Limit machining to an outline or rectangle within the selected work. Removing the limit keeps the operation’s geometry selection.",
        ),
    ),
    ("cutter", BOUNDARY_TOOL_HELP),
    ("offset", BOUNDARY_OFFSET_HELP),
];

pub(super) fn annotate(kind: &str, key: &str, exit: Option<&str>, field: &mut Value) {
    if field["tier"] == "hidden" {
        return;
    }
    use chipwise_cam::spec::{HoleCycle, operation_report};
    if kind == "guided" {
        if key == STEPOVER.client {
            field["label"] = json!("Maximum stepover");
            field["help"] = Card(
                "Maximum stepover",
                "",
                "Limit the sampled spacing across the strip in mm, both at contact and at the ball center. The widest section determines the row count. Narrow ends get closer rows. The first and last rows run half a space inside the guides.",
            ).value();
            return;
        }
        if key == SCALLOP_HEIGHT.client {
            field["unsetLabel"] = json!("Stepover only");
            field["help"] = Card(
                "Scallop height",
                "",
                "Set the residual height in mm above the normal stock allowance for the ball nose. A smaller target can add rows. The planner samples linked ball cuts on the selected mesh, including both guides. Verify the posted program and mesh precision before cutting.",
            ).value();
            return;
        }
    }
    if key == SCALLOP_HEIGHT.client {
        field["unsetLabel"] = json!("Fixed spacing");
        field["help"] = Card(
            "Scallop height",
            "",
            "Target ridge height above the valleys of neighboring passes, in millimetres. A ball nose at a fixed tool axis can space passes closer to follow this target. A small maximum spacing can already keep the passes closer. Clear the field to use fixed spacing. The plan samples interpass ridges on the drive mesh. Surface finish Ra is a separate cutting-data input.",
        ).value();
    }
    let adaptive_spacing = match (kind, key) {
        ("parallel", "stepover") => Some((
            "Maximum stepover",
            "Upper limit on the spacing between rows in the cutting plane.",
        )),
        ("waterline", "stepover") => Some((
            "Max flat stepover",
            "Upper limit on row spacing across detected flats.",
        )),
        ("waterline", "stepdown") => Some((
            "Maximum stepdown",
            "Upper limit on the vertical spacing between waterlines.",
        )),
        _ => None,
    };
    if let Some((label, text)) = adaptive_spacing {
        field["presentationWhen"] = json!({
            "when":{"key":SCALLOP_HEIGHT.client, "truthy":true},
            "label":label,
            "help":Card(label, "", text).value(),
        });
    }
    if key == TAB_HEIGHT.client {
        field["presentationWhen"] = json!({
            "when":{"key":TAB_PLANE.client, "equals":"center"},
            "label":"Total thickness",
            "help":CENTERED_TAB_HEIGHT.value(),
        });
    }
    if kind == adaptive::KIND {
        if key == FINE_STEPDOWN.client {
            field["unsetLabel"] = json!("Automatic");
        }
        if key == STAY_DOWN.client {
            field["help"] = Card(
                "Stay down within",
                "sameDepthReturn",
                "Limit travel below a full retract. Bends count along the route. Clear the field to use five tool diameters in Automatic or no distance limit in Stay low.",
            ).value();
            return;
        }
        if key == NO_ENGAGEMENT_FEED.client {
            field["help"] = Card(
                "No-engagement feed",
                "sameDepthReturn",
                "Feed for a return that clears stock and stays at cutting depth. Clear the field to follow the fastest of the cutting, lead-in and lead-out feeds. Cuts, ramps, plunges and retracts keep their own feeds.",
            ).value();
            return;
        }
    }
    if key == DEPTH.client
        && field["editable"] != true
        && matches!(
            operation_report(kind).hole_cycle,
            HoleCycle::Bore | HoleCycle::Counterbore | HoleCycle::Drill | HoleCycle::Peck
        )
    {
        field["label"] = json!("Model bore length");
        field["help"] = Card(
            "Model bore length",
            "boreLength",
            "Length of the modeled wall at this diameter. A shoulder can bound either end. The tool can travel farther to reach the wall or break through. Check Bottom height for the tool depth.",
        ).value();
        return;
    }
    if key == HEIGHTS.client {
        let exit_help = match exit {
            Some("drillPoint") => Some((
                "Drill exit",
                "drillPoint",
                "Tip at bottom stops the point at the selected depth. Full diameter through adds the point length, then any extra depth. Automatic uses the drilling cycle’s normal exit.",
                "Extra travel after the full diameter reaches bottom. The point extends farther. Zero adds no extra travel. A blank uses the cycle’s allowance.",
            )),
            Some("flatEnd") => Some((
                "Bore exit",
                "boreExit",
                "Stop at bottom ends the cut at the chosen depth. Break through also clears remaining stock along an open exit, then adds the extra depth. Automatic uses the normal bore depth.",
                "Extra travel after the end mill clears the through hole. Zero adds no extra travel. A blank uses the cycle’s allowance.",
            )),
            _ => None,
        };
        if let Some((label, figure, description, extra)) = exit_help {
            field["partHelp"]["tip"] = Card(label, figure, description).value();
            field["partHelp"]["breakThrough"] = Card("Break-through depth", figure, extra).value();
        }
        for slot in Slot::ALL {
            let description = match slot {
                Slot::Clearance => {
                    "Outer travel level for approaching and leaving the work. Measure from a reference or let the planner choose."
                }
                Slot::Retract => {
                    "Level to lift to between cuts when a retract is needed. A clear short link may stay lower."
                }
                Slot::Feed => {
                    "Level where the approach changes to feed motion before reaching the work. Choose a reference and allow room for the approach."
                }
                Slot::Top => {
                    "Upper limit of the cutting region. The cutter can approach from higher up."
                }
                Slot::Bottom => {
                    "Lower limit of the cut. Allowance and drill point settings can change where the tool tip stops."
                }
            };
            let part = format!("{}.from", slot.as_str());
            field["partHelp"][part] = Card(slot.label(), "heightLevels", description).value();
        }
    }
    if key == HEIGHTS.client || key == BOUNDARY.client {
        let parts = if key == HEIGHTS.client {
            HEIGHT_HELP
        } else {
            BOUNDARY_HELP
        };
        for (part, card) in parts {
            field["partHelp"][*part] = card.value();
        }
        if key == HEIGHTS.client && kind == adaptive::KIND {
            field["partHelp"]["retraction"] = Card(
                "Between passes",
                "sameDepthOrRetract",
                "Automatic compares the time for a clear return, a short lift and a full retract. Stay low prefers a clear return at cutting depth. Both respect Stay down within on Linking. Up to retract always lifts between passes.",
            ).value();
        }
        return;
    }
    if key == TAB_SHAPE.client || key == TAB_WIDTH.client {
        let mut help = Card("Holding tab profiles", "tabSections",
            "Measure a triangular tab's width at the tab plane, which is the base of the one-sided section shown here. For rectangular and ramped tabs, measure across the flat top. A flat cutter travels level for one tool diameter over a single peak.").value();
        for choice in TAB_SHAPE.choices {
            help["labels"][choice.value] = json!(choice.label);
        }
        field["help"] = help;
        return;
    }
    let card = PER_KIND
        .iter()
        .find(|(kinds, setting, _)| setting.client == key && kinds.contains(&kind))
        .map(|(_, _, card)| card)
        .or_else(|| {
            COMMON
                .iter()
                .find(|(setting, _)| setting.client == key)
                .map(|(_, card)| card)
        });
    if let Some(card) = card {
        field["help"] = card.value();
    }
}
