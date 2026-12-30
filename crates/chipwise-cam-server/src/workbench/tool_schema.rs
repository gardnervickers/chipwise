//! Inventory spans more families than job cutters. One set of descriptors
//! drives the editor, storage validation and the planner boundary.
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::OnceLock;

type Name = &'static str;
#[derive(Clone, Serialize)]
pub(super) struct Field {
    pub key: Name,
    pub label: Name,
    pub unit: Name,
    pub input: Name,
    pub required: bool,
    pub options: &'static [Name],
    pub form: Option<Name>,
}

fn field(key: Name, label: Name, unit: Name) -> Field {
    Field {
        key,
        label,
        unit,
        input: "positive",
        required: true,
        options: &[],
        form: None,
    }
}
fn mm(key: Name, label: Name) -> Field {
    field(key, label, "mm")
}
fn angle(key: Name, label: Name) -> Field {
    field(key, label, "°").input("angle")
}
fn text(key: Name, label: Name) -> Field {
    field(key, label, "").input("text")
}
fn choice(key: Name, label: Name, options: &'static [Name]) -> Field {
    Field {
        options,
        ..field(key, label, "").input("choice")
    }
}
impl Field {
    fn optional(self) -> Self {
        Self {
            required: false,
            ..self
        }
    }
    fn input(self, input: Name) -> Self {
        Self { input, ..self }
    }
    fn for_form(self, form: Name) -> Self {
        Self {
            form: Some(form),
            ..self
        }
    }
}

#[derive(Serialize)]
pub(super) struct ToolType {
    pub id: Name,
    pub label: Name,
    pub group: Name,
    pub planner: bool,
    pub disabled: bool,
    pub geometry: Vec<Field>,
    pub recipe: Vec<Field>,
}
fn kind(group: Name, id: Name, label: Name, geometry: Vec<Field>, recipe: Vec<Field>) -> ToolType {
    ToolType {
        id,
        label,
        group,
        planner: false,
        disabled: false,
        geometry,
        recipe,
    }
}
fn diameter() -> Field {
    mm("diameter", "Diameter")
}
fn tip() -> Field {
    mm("tip_diameter", "Tip diameter").input("nonnegative")
}
fn corner() -> Field {
    mm("corner_radius", "Corner radius").input("nonnegative")
}
fn pitch() -> Field {
    mm("pitch_mm", "Pitch")
}
fn neck_d() -> Field {
    mm("neck_diameter", "Neck diameter")
}
fn neck_l() -> Field {
    mm("neck_length", "Neck length")
}
fn feed() -> Field {
    field("feed", "Cutting", "mm/min")
}
fn rpm() -> Field {
    field("rpm", "Spindle", "rpm")
}
fn power() -> Field {
    field("power", "Power", "W")
}
fn current() -> Field {
    field("current", "Current", "A")
}
fn nozzle() -> Field {
    mm("nozzle_diameter", "Nozzle diameter")
}
fn wire() -> Field {
    mm("wire_diameter", "Wire diameter")
}
fn wire_feed() -> Field {
    field("wire_feed", "Wire feed", "mm/min")
}

fn rotary(group: Name, id: Name, label: Name, planner: bool, extra: Vec<Field>) -> ToolType {
    let mut geometry = vec![diameter()];
    if id == "barrel_mill" {
        // The conical barrel derives its maximum diameter.
        geometry[0].form = Some("!taper");
    }
    geometry.extend(extra);
    let cutting = match id {
        "slot_mill" => "Head thickness",
        "thread_mill" => "Tooth height",
        _ => "Flute length",
    };
    geometry.extend([
        field("flutes", "Flutes", "").input("integer"),
        mm("flute_length", cutting),
        if id == "slot_mill" {
            mm("shank_diameter", "Shank diameter")
        } else {
            mm("shank_diameter", "Shank diameter").optional()
        },
        mm("stickout", "Stickout"),
        mm("overall_length", "Overall length"),
        mm("holder_diameter", "Holder diameter"),
        mm("holder_length", "Holder length"),
        text("tool_material", "Tool material").optional(),
    ]);
    let mut recipe = vec![rpm()];
    if !matches!(id, "tap" | "tap_left") {
        recipe.push(feed());
    }
    if group == "Milling" && id != "thread_mill" {
        recipe.extend([
            field("plunge", "Plunge / ramp", "mm/min"),
            mm("stepdown", "Stepdown / peck"),
            mm("stepover", "Stepover"),
        ]);
    } else if id == "drill" {
        recipe.push(mm("stepdown", "Stepdown / peck"));
    }
    ToolType {
        planner,
        ..kind(group, id, label, geometry, recipe)
    }
}
fn turning(id: Name, label: Name, mut geometry: Vec<Field>) -> ToolType {
    geometry.extend([
        choice("hand", "Hand", &["Right", "Left", "Neutral"]),
        mm("nose_radius", "Nose radius").input("nonnegative"),
        mm("insert_thickness", "Insert thickness"),
        mm("shank_width", "Shank width"),
        mm("shank_height", "Shank height"),
        mm("overall_length", "Overall length"),
        field("orientation", "Orientation", "°")
            .input("signed")
            .optional(),
        text("insert_code", "Insert designation").optional(),
        text("tool_material", "Insert material").optional(),
        text("clamping", "Clamping").optional(),
        mm("head_length", "Head length").optional(),
        choice(
            "compensation",
            "Compensation point",
            &["Tip tangent", "Tip", "Tip center", "Insert center"],
        )
        .optional(),
        choice(
            "rotation",
            "Spindle rotation",
            &["Clockwise", "Counterclockwise"],
        )
        .optional(),
        text("holder_code", "Holder designation").optional(),
    ]);
    kind(
        "Turning",
        id,
        label,
        geometry,
        vec![
            rpm(),
            field("surface_speed", "Surface speed", "m/min"),
            field("feed_per_rev", "Feed per revolution", "mm/rev"),
            mm("depth", "Depth of cut"),
        ],
    )
}
fn cutting(id: Name, label: Name, mut geometry: Vec<Field>, mut recipe: Vec<Field>) -> ToolType {
    geometry.extend([
        mm("kerf", "Kerf width"),
        mm("standoff", "Standoff").input("nonnegative"),
    ]);
    recipe.extend([
        feed(),
        field("pierce_delay", "Pierce delay", "s").input("nonnegative"),
    ]);
    kind("Cutting", id, label, geometry, recipe)
}
fn deposit(id: Name, label: Name, mut geometry: Vec<Field>, mut recipe: Vec<Field>) -> ToolType {
    geometry.extend([
        nozzle(),
        mm("standoff", "Standoff"),
        text("holder_code", "Holder").optional(),
    ]);
    recipe.extend([
        mm("bead_width", "Bead width"),
        mm("layer_thickness", "Layer thickness"),
        field("feed", "Travel feed", "mm/min"),
        field("gas_flow", "Gas flow", "L/min"),
    ]);
    kind("Depositing", id, label, geometry, recipe)
}

fn build() -> Vec<ToolType> {
    let mill = |id, label, planner, extra| rotary("Milling", id, label, planner, extra);
    let holes = |id, label, planner, extra| rotary("Hole making", id, label, planner, extra);
    let point = || angle("point_angle", "Point angle");
    let taper = || angle("taper_angle", "Taper per side");
    let lead = || mm("lead_mm", "Lead length").optional();
    let mut types = vec![
        mill("end_mill", "Flat end mill", true, vec![]),
        mill("ball_mill", "Ball end mill", true, vec![]),
        mill(
            "bull_mill",
            "Bull nose end mill",
            true,
            vec![mm("corner_radius", "Corner radius")],
        ),
        mill("face_mill", "Face mill", true, vec![corner().optional()]),
        mill(
            "chamfer_mill",
            "Chamfer mill",
            true,
            vec![angle("angle", "Included angle"), tip()],
        ),
        mill("slot_mill", "Slot mill", true, vec![neck_d(), neck_l()]),
        mill(
            "thread_mill",
            "Thread mill",
            true,
            vec![
                neck_d(),
                neck_l(),
                choice(
                    "thread_form",
                    "Thread form",
                    &["single_point", "multi_form"],
                )
                .optional(),
                choice("thread_hand", "Thread hand", &["right", "left"]).optional(),
                pitch().optional(),
                mm("min_pitch_mm", "Minimum pitch").optional(),
                mm("max_pitch_mm", "Maximum pitch").optional(),
                field("tooth_count", "Number of teeth", "")
                    .input("integer")
                    .optional(),
                angle("thread_angle", "Thread profile angle").optional(),
            ],
        ),
        mill(
            "radius_mill",
            "Radius mill",
            false,
            vec![mm("corner_radius", "Concave radius"), tip()],
        ),
        mill(
            "dovetail_mill",
            "Dovetail mill",
            false,
            vec![
                angle("angle", "Included angle"),
                corner().optional(),
                neck_d(),
                neck_l(),
            ],
        ),
        mill(
            "tapered_mill",
            "Tapered mill",
            false,
            vec![tip(), taper(), corner()],
        ),
        mill(
            "lollipop_mill",
            "Lollipop mill",
            false,
            vec![angle("angle", "Undercut angle"), neck_d(), neck_l()],
        ),
        mill(
            "engraving_mill",
            "Engraving cutter",
            false,
            vec![tip(), point()],
        ),
        mill(
            "barrel_mill",
            "Barrel mill",
            false,
            vec![
                choice("barrel.form", "Profile", &["tangent", "taper", "lens"]),
                mm("barrel.profile_radius", "Profile radius"),
                mm("barrel.contact_zone_length", "Contact zone length"),
                mm("barrel.crown_height", "Crown height").for_form("tangent"),
                tip().for_form("taper"),
                taper().for_form("taper"),
                corner().optional(),
                neck_d().optional(),
                neck_l().optional(),
            ],
        ),
        mill(
            "oval_mill",
            "Oval segment mill",
            false,
            vec![
                mm("profile_radius", "Profile radius"),
                mm("crown_height", "Crown height"),
                corner(),
                tip(),
            ],
        ),
        holes("drill", "Drill", true, vec![point()]),
        holes("spot_drill", "Spot drill", true, vec![point()]),
        holes(
            "center_drill",
            "Center drill",
            false,
            vec![
                point(),
                mm("pilot_diameter", "Pilot diameter"),
                mm("pilot_length", "Pilot length"),
                angle("angle", "Included angle"),
            ],
        ),
        holes(
            "block_drill",
            "Block drill",
            false,
            vec![point(), mm("block_width", "Block width")],
        ),
        holes(
            "counterbore",
            "Counterbore",
            false,
            vec![
                mm("pilot_diameter", "Pilot diameter"),
                mm("pilot_length", "Pilot length"),
            ],
        ),
        holes(
            "countersink",
            "Countersink",
            false,
            vec![angle("angle", "Included angle"), tip()],
        ),
        holes("reamer", "Reamer", true, vec![]),
        holes(
            "boring_bar",
            "Boring bar",
            false,
            vec![mm("min_bore", "Minimum bore"), corner().optional()],
        ),
        holes("tap", "Tap · right hand", true, vec![pitch(), lead()]),
        holes("tap_left", "Tap · left hand", false, vec![pitch(), lead()]),
    ];
    let insert = || {
        vec![
            choice(
                "insert_shape",
                "Insert shape",
                &[
                    "Round",
                    "Triangle",
                    "Square",
                    "Diamond",
                    "Trigon",
                    "Parallelogram",
                    "Pentagon",
                    "Hexagon",
                    "Octagon",
                ],
            ),
            mm("inscribed_circle", "Inscribed circle"),
            angle("insert_angle", "Insert angle").optional(),
            angle("relief_angle", "Relief angle")
                .input("nonnegative")
                .optional(),
            angle("lead_angle", "Lead angle").input("signed").optional(),
        ]
    };
    let location = || choice("location", "Location", &["External", "Internal", "Face"]);
    types.extend([
        turning("turning_general", "General turning", insert()),
        turning(
            "turning_boring",
            "Turning boring bar",
            [
                insert(),
                vec![
                    mm("min_bore", "Minimum bore"),
                    mm("bar_diameter", "Bar diameter"),
                ],
            ]
            .concat(),
        ),
        turning(
            "turning_grooving",
            "Grooving / parting",
            vec![
                location(),
                mm("insert_width", "Groove width"),
                mm("insert_length", "Insert length").optional(),
                mm("body_width", "Body width").optional(),
                mm("groove_depth", "Maximum depth"),
                angle("edge_angle", "Edge angle").input("signed").optional(),
            ],
        ),
        turning(
            "turning_threading",
            "Thread turning",
            vec![
                location(),
                pitch(),
                angle("thread_angle", "Thread angle"),
                mm("min_pitch_mm", "Minimum pitch").optional(),
                mm("max_pitch_mm", "Maximum pitch").optional(),
                choice("thread_tip", "Thread tip", &["Flat", "Point", "Round"]).optional(),
                mm("tip_width", "Flat width").optional(),
                mm("tip_radius", "Tip radius").optional(),
                mm("insert_length", "Insert length"),
            ],
        ),
        cutting(
            "waterjet",
            "Waterjet",
            vec![nozzle(), mm("orifice", "Orifice diameter")],
            vec![
                field("pressure", "Pressure", "bar"),
                field("abrasive_flow", "Abrasive flow", "g/min"),
            ],
        ),
        cutting(
            "laser",
            "Laser cutter",
            vec![nozzle(), mm("focus", "Focal length")],
            vec![power(), field("frequency", "Frequency", "Hz")],
        ),
        cutting(
            "plasma",
            "Plasma cutter",
            vec![nozzle()],
            vec![current(), field("voltage", "Arc voltage", "V")],
        ),
        deposit(
            "arc_wire",
            "Electric arc wire",
            vec![wire()],
            vec![current(), field("voltage", "Arc voltage", "V"), wire_feed()],
        ),
        deposit(
            "laser_wire",
            "Laser wire",
            vec![wire()],
            vec![power(), wire_feed()],
        ),
        deposit(
            "laser_powder",
            "Laser powder",
            vec![mm("spot", "Spot diameter")],
            vec![power(), field("powder_flow", "Powder flow", "g/min")],
        ),
        kind(
            "Inspection",
            "probe",
            "Touch probe",
            vec![
                mm("diameter", "Ball diameter"),
                mm("stylus_length", "Stylus length"),
                mm("shank_diameter", "Stem diameter"),
                mm("body_diameter", "Body diameter"),
                mm("overall_length", "Overall length"),
            ],
            vec![
                field("approach_feed", "Approach feed", "mm/min"),
                field("probe_feed", "Measuring feed", "mm/min"),
            ],
        ),
        kind(
            "Holders",
            "holder",
            "Tool holder",
            vec![
                text("interface", "Spindle interface"),
                mm("gauge_length", "Gauge length"),
                field("segments", "Sections from the nose", "mm").input("segments"),
            ],
            vec![],
        ),
        // Specialty tools represented by Autodesk post processors.
        kind(
            "Specialty",
            "wire",
            "Wire EDM",
            vec![wire(), mm("kerf", "Kerf width")],
            vec![feed(), current()],
        ),
        kind(
            "Specialty",
            "grinder",
            "Grinding wheel",
            vec![
                diameter(),
                mm("width", "Wheel width"),
                mm("bore", "Arbor bore"),
            ],
            vec![rpm(), feed()],
        ),
        kind(
            "Specialty",
            "welder",
            "Welder",
            vec![nozzle(), wire()],
            vec![current(), wire_feed(), feed()],
        ),
        kind(
            "Specialty",
            "marker",
            "Marker",
            vec![mm("diameter", "Tip diameter")],
            vec![feed()],
        ),
    ]);
    for (group, id, label) in [
        ("Milling", "form_mill", "Custom form mill"),
        ("Turning", "turning_custom", "Custom form turning tool"),
    ] {
        types.push(ToolType {
            disabled: true,
            ..kind(group, id, label, vec![], vec![])
        });
    }
    types
}

pub(super) fn types() -> &'static [ToolType] {
    static TYPES: OnceLock<Vec<ToolType>> = OnceLock::new();
    TYPES.get_or_init(build)
}

pub(super) fn about() -> Vec<Field> {
    vec![
        text("name", "Name"),
        text("folder", "Folder").optional(),
        text("vendor", "Vendor").optional(),
        text("product_id", "Product code").optional(),
        text("product_link", "Product link").optional(),
        text("notes", "Notes").optional(),
    ]
}

pub(super) fn manifest() -> Value {
    json!({"types":types(), "about":about(),
           "jobFields":super::TOOL_FIELDS, "readOnlyInJob":["tool_material","thread_form","thread_hand","min_pitch_mm","max_pitch_mm","thread_angle","tooth_count"],
           "jobVariants":[{"id":"tap_left","source":"tap","key":"thread_hand","value":"left"}]})
}
