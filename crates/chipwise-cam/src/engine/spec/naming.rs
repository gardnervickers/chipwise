//! Display names for native source operations.

use serde_json::{Map, Value};

use super::{OpKind, settings};

#[derive(Clone, Copy)]
pub(crate) enum NamingSpec {
    Generic,
    Fixed(&'static str),
    Geometry(fn(&Value) -> String),
    Tap,
    /// These surface strategies accept a finish-strategy label override.
    Surface(SurfaceFinish),
}

impl NamingSpec {
    pub(crate) fn name(self, kind: &str, geometry: &Value) -> String {
        match self {
            Self::Generic => generic_name(kind),
            Self::Fixed(label) => label.into(),
            Self::Geometry(name) => name(geometry),
            Self::Tap => tap(geometry),
            Self::Surface(finish) => finish.geometry_label(geometry).into(),
        }
    }

    pub(crate) fn operation_name(
        self,
        kind: &str,
        geometry: &Value,
        overrides: &Map<String, Value>,
    ) -> String {
        match self {
            // The stored tap-mode choice can give a tap operation a thread mill label.
            Self::Tap
                if overrides
                    .get(settings::TAP_MODE.native)
                    .and_then(Value::as_str)
                    == Some("threadMill") =>
            {
                thread(geometry)
            }
            Self::Surface(_) => overrides
                .get(settings::FINISH_STRATEGY.native)
                .and_then(Value::as_str)
                .and_then(SurfaceFinish::from_override)
                .map_or_else(
                    || self.name(kind, geometry),
                    |finish| finish.base_label().into(),
                ),
            _ => self.name(kind, geometry),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum SurfaceFinish {
    Parallel,
    Waterline,
    Scallop,
}

impl SurfaceFinish {
    // These are stored finish-strategy choices.
    fn from_override(choice: &str) -> Option<Self> {
        match choice {
            "parallel" => Some(Self::Parallel),
            "waterline" => Some(Self::Waterline),
            "scallop" => Some(Self::Scallop),
            _ => None,
        }
    }

    fn base_label(self) -> &'static str {
        match self {
            Self::Parallel => "Parallel surface finish",
            Self::Waterline => "Waterline surface finish",
            Self::Scallop => "Scallop surface finish",
        }
    }

    fn geometry_label(self, geometry: &Value) -> &'static str {
        match self {
            Self::Parallel if geometry["slope_to_deg"].is_number() => {
                "Parallel finish — shallow surfaces"
            }
            Self::Parallel if geometry["cross_finish"] == true => "Cross finish surface",
            Self::Parallel if geometry["ball_rest"] == true => "Rest finish shallow contours",
            Self::Waterline if geometry["slope_from_deg"].is_number() => {
                "Waterline finish — steep walls"
            }
            _ => self.base_label(),
        }
    }
}

pub(super) const FACING: NamingSpec = NamingSpec::Fixed("Face stock");
pub(super) const ROUGHING: NamingSpec = NamingSpec::Geometry(roughing);
pub(super) const PARALLEL: NamingSpec = NamingSpec::Surface(SurfaceFinish::Parallel);
pub(super) const WATERLINE: NamingSpec = NamingSpec::Surface(SurfaceFinish::Waterline);
pub(super) const SWARF: NamingSpec = NamingSpec::Fixed("Swarf flank finish");
pub(super) const SCALLOP: NamingSpec = NamingSpec::Surface(SurfaceFinish::Scallop);
pub(super) const STEEP_SHALLOW: NamingSpec = NamingSpec::Fixed("Steep and shallow finish");
pub(super) const FLAT: NamingSpec = NamingSpec::Geometry(flat);
pub(super) const PROFILE: NamingSpec = NamingSpec::Geometry(profile);
pub(super) const SPOT: NamingSpec = NamingSpec::Geometry(spot);
pub(super) const TAP: NamingSpec = NamingSpec::Tap;
pub(super) const HOLES: NamingSpec =
    NamingSpec::Geometry(|geometry| hole_group("Machine", geometry));
pub(super) const COUNTERBORE: NamingSpec =
    NamingSpec::Geometry(|geometry| hole_group("Counterbore", geometry));
pub(super) const SLOT: NamingSpec = NamingSpec::Geometry(slot);
pub(super) const THREAD: NamingSpec = NamingSpec::Geometry(thread);
pub(super) const CHAMFER: NamingSpec = NamingSpec::Geometry(chamfer);

/// Registry and client aliases keep the generic label derived from their spelling.
pub(crate) fn native_naming(kind: &str) -> NamingSpec {
    kind.parse::<OpKind>()
        .map_or(NamingSpec::Generic, |kind| kind.spec().naming)
}

fn generic_name(kind: &str) -> String {
    let words = kind.replace('_', " ");
    let mut chars = words.chars();
    chars.next().map_or_else(
        || "Machining operation".into(),
        |first| first.to_uppercase().chain(chars).collect(),
    )
}

fn with_z(label: &str, value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| label.into(), |z| format!("{label} Z{z}"))
}

fn roughing(geometry: &Value) -> String {
    if geometry["generated_rest"] == true {
        with_z("Rest roughing", &geometry["floor_z"])
    } else {
        "Rough stock".into()
    }
}

fn profile(geometry: &Value) -> String {
    if geometry["wall_stock_preparation"] == true {
        return "Rough outside wall stock".into();
    }
    let key = geometry["target_key"].as_str().unwrap_or("");
    let label = if key.starts_with("island-") {
        "Finish island wall"
    } else if key.starts_with("shoulder-") {
        "Finish shoulder wall"
    } else if key.starts_with("wall-") {
        "Finish pocket wall"
    } else if geometry["needs_roughing"] == true {
        "Finish outside wall"
    } else if super::contour::has_walls(geometry) {
        "Finish wall"
    } else {
        return "Mill outside profile".into();
    };
    with_z(label, &geometry["floor_z"])
}

fn flat(geometry: &Value) -> String {
    let label = if geometry["floor_rest_tool"].is_string() {
        "Finish floor rest"
    } else if geometry["sharp_pocket"].is_object() {
        "Finish open pocket floor"
    } else if geometry["top_face"] == true {
        "Finish top face"
    } else {
        "Finish floor"
    };
    with_z(label, &geometry["flat_levels"][0]["z"])
}

fn chamfer(geometry: &Value) -> String {
    let label = if geometry["modeled"] == true {
        "Mill modeled chamfers"
    } else {
        match geometry["target_filter"].as_str() {
            Some("allHoleEdges") => "Deburr hole edges",
            Some("allOuterTopEdges") => "Deburr outside rim",
            _ => "Chamfer and deburr edges",
        }
    };
    with_z(label, &geometry["top_z"])
}

fn slot(geometry: &Value) -> String {
    geometry["width"]
        .as_f64()
        .map_or_else(|| "Mill slot".into(), |w| format!("Mill {w} mm slot"))
}

fn hole_count(geometry: &Value) -> usize {
    geometry["centers"].as_array().map_or(0, Vec::len)
}

fn hole_noun(count: usize) -> &'static str {
    if count == 1 { "hole" } else { "holes" }
}

fn hole_group(label: &str, geometry: &Value) -> String {
    let count = hole_count(geometry);
    match (geometry["diameter"].as_f64(), count) {
        (Some(diameter), 1..) => format!("{label} {count} × Ø{diameter} mm"),
        (_, 1..) => format!("{label} {count} {}", hole_noun(count)),
        _ => label.into(),
    }
}

fn spot(geometry: &Value) -> String {
    let count = hole_count(geometry);
    if count > 0 {
        format!("Spot drill {count} {}", hole_noun(count))
    } else {
        "Spot drill holes".into()
    }
}

pub(crate) fn tap_designation(major: f64, pitch: f64) -> String {
    format!("M{major}x{pitch}")
}

fn tap(geometry: &Value) -> String {
    let count = hole_count(geometry);
    if count == 0 {
        return "Tap holes".into();
    }
    if let Some(designation) = geometry["designation"].as_str() {
        return format!("Tap {designation} × {count}");
    }
    match (geometry["major"].as_f64(), geometry["pitch"].as_f64()) {
        (Some(major), Some(pitch)) => format!("Tap {} × {count}", tap_designation(major, pitch)),
        _ => "Tap holes".into(),
    }
}

fn thread(geometry: &Value) -> String {
    if geometry["external"] == true {
        return format!(
            "Thread mill {}",
            geometry["designation"].as_str().unwrap_or("boss")
        );
    }
    let designation = geometry["designation"]
        .as_str()
        .or_else(|| geometry["spec"].as_str());
    match (designation, hole_count(geometry)) {
        (Some(spec), count @ 1..) => format!("Thread mill {spec} × {count}"),
        _ => "Thread mill holes".into(),
    }
}
