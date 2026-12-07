use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub schema_version: u32,
    pub name: String,
    pub units: Units,
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub holders: Vec<Holder>,
}

impl Library {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name: name.into(),
            units: Units::Mm,
            tools: Vec::new(),
            holders: Vec::new(),
        }
    }

    pub fn holder_for<'a>(&'a self, tool: &'a Tool) -> Option<&'a Holder> {
        match tool.holder.as_ref()? {
            HolderRef::Id(id) => self.holders.iter().find(|holder| holder.id == *id),
            HolderRef::Inline(holder) => Some(holder),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Mm,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    FlatEndmill,
    BallEndmill,
    BullnoseEndmill,
    /// A circle-segment end mill with a tangent, taper, or lens profile.
    BarrelEndmill,
    SingleFluteEndmill,
    ChamferMill,
    FaceMill,
    SpotDrill,
    Drill,
    Tap,
    ThreadMill,
    Reamer,
    BoringBar,
    Counterbore,
    Countersink,
    Engraver,
    SlotMill,
    Dovetail,
    Lollipop,
    Probe,
    #[default]
    Other,
}

impl ToolKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::FlatEndmill => "flat end mill",
            Self::BallEndmill => "ball end mill",
            Self::BullnoseEndmill => "bullnose end mill",
            Self::BarrelEndmill => "barrel end mill",
            Self::SingleFluteEndmill => "single-flute end mill",
            Self::ChamferMill => "chamfer mill",
            Self::FaceMill => "face mill",
            Self::SpotDrill => "spot drill",
            Self::Drill => "drill",
            Self::Tap => "tap",
            Self::ThreadMill => "thread mill",
            Self::Reamer => "reamer",
            Self::BoringBar => "boring bar",
            Self::Counterbore => "counterbore",
            Self::Countersink => "countersink",
            Self::Engraver => "engraver",
            Self::SlotMill => "slot mill",
            Self::Dovetail => "dovetail",
            Self::Lollipop => "lollipop mill",
            Self::Probe => "probe",
            Self::Other => "tool",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coolant {
    Flood,
    Mist,
    Air,
    ThroughSpindle,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_id: Option<String>,
    pub kind: ToolKind,
    pub material: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coating: Option<String>,
    pub units: Units,
    pub geometry: Geometry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder: Option<HolderRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gauge_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stickout: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stickout_is_estimate: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coolant_capabilities: Vec<Coolant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutting_data_overrides: Option<Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub source: ToolSource,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl Tool {
    /// Format a controller tool label with the circle-segment dimensions when available.
    pub fn post_comment(&self, label: &str) -> String {
        if self.kind != ToolKind::BarrelEndmill {
            return label.to_owned();
        }
        let (Some(barrel), Ok(diameters)) =
            (self.geometry.barrel, self.geometry.barrel_diameters())
        else {
            return label.to_owned();
        };
        let form = match barrel.form {
            BarrelKind::Tangent => "tangent",
            BarrelKind::Taper => "conical",
            BarrelKind::Lens => "lens",
        };
        format!(
            "{label} {form} barrel D{:.4} tip D{:.4} R{:.4} mm",
            diameters.maximum, diameters.tip, barrel.profile_radius,
        )
    }

    pub fn inline_holder(&self) -> Option<&Holder> {
        match self.holder.as_ref()? {
            HolderRef::Inline(holder) => Some(holder),
            HolderRef::Id(_) => None,
        }
    }

    /// Axial length of the exposed cutting edges, including a drill's point.
    /// Both flute length and below-holder length must be known.
    pub fn effective_cutting_length(&self) -> Option<f64> {
        Some(positive(self.geometry.flute_length?)?.min(positive(self.stickout?)?))
    }

    /// Axial reach from the tip to the first interference at the opening.
    /// Opening width is a centered cylindrical clearance at the holder axis.
    /// Without a width or holder envelope, no holder entry is credited.
    pub fn max_reachable_depth(
        &self,
        holder: Option<&Holder>,
        opening_width: Option<f64>,
    ) -> Option<f64> {
        let stickout = positive(self.stickout?)?;
        let holder = holder.or_else(|| self.inline_holder());
        let entry = match (holder, opening_width) {
            (Some(holder), Some(width)) => holder.entry_depth(width),
            _ => 0.0,
        };
        Some(stickout + entry)
    }

    /// Distance from the cutter tip to the assembly's spindle gauge line.
    pub fn assembly_gauge_length(&self, holder: Option<&Holder>) -> Option<f64> {
        self.gauge_length.or_else(|| {
            let holder = holder.or_else(|| self.inline_holder())?;
            Some(positive(holder.gauge_length?)? + self.measured_stickout()?)
        })
    }

    pub(crate) fn measured_stickout(&self) -> Option<f64> {
        if self.stickout_is_estimate {
            return None;
        }
        positive(self.stickout?)
    }
}

fn positive(value: f64) -> Option<f64> {
    (value.is_finite() && value > 0.0).then_some(value)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diameter: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flute_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overall_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shank_diameter: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neck_diameter: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neck_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip_angle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taper_angle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tip_diameter: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub helix_angle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_pitch: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_pitch: Option<f64>,
    /// A tap's tip travel past the last full thread, in length units.
    /// Plug taps have a longer lead than bottoming taps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lead: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_size: Option<String>,
    /// The circle-segment parameters for a barrel end mill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub barrel: Option<BarrelGeometry>,
}

/// The catalog shape of a circle-segment end mill.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarrelKind {
    /// Oval side cutter with its widest point at the axial crown.
    Tangent,
    /// Conical barrel, tangent to a virtual cone at the flute end.
    Taper,
    /// Spherical end face blended into a cylindrical side.
    Lens,
}

/// Parameters shared by the circle-segment forms, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarrelGeometry {
    /// Placement of the circle segment relative to the tool axis.
    pub form: BarrelKind,
    /// Radius of the main cutting circle in the meridian plane.
    pub profile_radius: f64,
    /// Meridian length centered on the main arc, available for contact control.
    pub contact_zone_length: f64,
    /// Tip-to-crown distance, required for the tangent form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crown_height: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HolderRef {
    Id(String),
    Inline(Holder),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Holder {
    pub id: String,
    pub name: String,
    pub segments: Vec<HolderSegment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gauge_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spindle_taper: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HolderSegment {
    pub lower_diameter: f64,
    pub upper_diameter: f64,
    pub height: f64,
}

impl HolderSegment {
    pub(crate) fn has_dimensions(&self) -> bool {
        positive(self.lower_diameter).is_some()
            && positive(self.upper_diameter).is_some()
            && positive(self.height).is_some()
    }
}

impl Holder {
    /// Ordered (z, radius) pairs measured from the holder face toward the spindle.
    /// Repeated z values preserve diameter steps at segment boundaries.
    pub fn envelope(&self) -> Vec<(f64, f64)> {
        let mut z = 0.0;
        let mut points = Vec::with_capacity(self.segments.len() * 2);
        for segment in &self.segments {
            points.push((z, segment.lower_diameter / 2.0));
            z += segment.height;
            points.push((z, segment.upper_diameter / 2.0));
        }
        points
    }

    fn entry_depth(&self, opening: f64) -> f64 {
        let mut depth = 0.0;
        for segment in &self.segments {
            if !segment.has_dimensions() || segment.lower_diameter > opening {
                break;
            }
            if segment.upper_diameter > opening {
                depth += segment.height * (opening - segment.lower_diameter)
                    / (segment.upper_diameter - segment.lower_diameter);
                break;
            }
            depth += segment.height;
        }
        depth
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolSource {
    pub format: SourceFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_unit: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    Fusion,
    Linuxcnc,
    #[default]
    Chipwise,
}
