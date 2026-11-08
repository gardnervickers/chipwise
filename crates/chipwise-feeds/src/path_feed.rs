//! Equal-orbit-time feed-reference conversions. These are kinematics, not a
//! cutting-load or engagement model. Feed caps are reported without clamping.
use crate::models::FeedsError;
use serde::{de, Deserialize, Deserializer, Serialize};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Internal,
    External,
}
impl<'de> Deserialize<'de> for Side {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match String::deserialize(deserializer)?.as_str() {
            "internal" => Ok(Self::Internal),
            "external" => Ok(Self::External),
            _ => Err(de::Error::custom("side must be internal or external")),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanarFeedReference {
    Contour,
    ToolCenter,
}
impl<'de> Deserialize<'de> for PlanarFeedReference {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match String::deserialize(deserializer)?.as_str() {
            "contour" => Ok(Self::Contour),
            "tool_center" => Ok(Self::ToolCenter),
            _ => Err(de::Error::custom(
                "input_reference must be contour or tool_center",
            )),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HelicalFeedReference {
    ContourXy,
    #[serde(rename = "contour_3d")]
    Contour3d,
    ToolCenterXy,
    #[serde(rename = "tool_center_3d")]
    ToolCenter3d,
}
impl<'de> Deserialize<'de> for HelicalFeedReference {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match String::deserialize(deserializer)?.as_str() {
            "contour_xy" => Ok(Self::ContourXy),
            "contour_3d" => Ok(Self::Contour3d),
            "tool_center_xy" => Ok(Self::ToolCenterXy),
            "tool_center_3d" => Ok(Self::ToolCenter3d),
            _ => Err(de::Error::custom(
                "input_reference must explicitly name contour/tool_center and xy/3d",
            )),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanarFeedInput {
    pub feed_mm_min: f64,
    pub input_reference: PlanarFeedReference,
    pub contour_diameter_mm: f64,
    pub cutter_diameter_mm: f64,
    pub side: Side,
    pub max_feed_mm_min: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CircularFeedResult {
    pub contour_diameter_mm: f64,
    pub tool_center_diameter_mm: f64,
    pub contour_feed_mm_min: f64,
    pub tool_center_feed_mm_min: f64,
    pub contour_to_center_multiplier: f64,
    pub applied_multiplier: f64,
    pub input_reference: PlanarFeedReference,
    pub side: Side,
    pub max_feed_mm_min: f64,
    pub within_feed_limit: bool,
}
pub fn planar_circular_feed(input: &PlanarFeedInput) -> Result<CircularFeedResult, FeedsError> {
    for (name, value) in [
        ("feed_mm_min", input.feed_mm_min),
        ("contour_diameter_mm", input.contour_diameter_mm),
        ("cutter_diameter_mm", input.cutter_diameter_mm),
        ("max_feed_mm_min", input.max_feed_mm_min),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(FeedsError::new(format!(
                "{name} must be finite and positive"
            )));
        }
    }
    let center_diameter = input.contour_diameter_mm
        + match input.side {
            Side::Internal => -input.cutter_diameter_mm,
            Side::External => input.cutter_diameter_mm,
        };
    if center_diameter <= 0.0 {
        return Err(FeedsError::new(
            "internal contour diameter must exceed cutter diameter",
        ));
    }
    let multiplier = center_diameter / input.contour_diameter_mm;
    if !multiplier.is_finite() || multiplier <= 0.0 {
        return Err(FeedsError::new(
            "circular feed conversion is outside the finite numeric range",
        ));
    }
    let (center_feed, contour_feed) = match input.input_reference {
        PlanarFeedReference::Contour => (input.feed_mm_min * multiplier, input.feed_mm_min),
        PlanarFeedReference::ToolCenter => (input.feed_mm_min, input.feed_mm_min / multiplier),
    };
    if [center_diameter, multiplier, center_feed, contour_feed]
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return Err(FeedsError::new(
            "circular feed conversion is outside the finite numeric range",
        ));
    }
    Ok(CircularFeedResult {
        contour_diameter_mm: input.contour_diameter_mm,
        tool_center_diameter_mm: center_diameter,
        contour_feed_mm_min: contour_feed,
        tool_center_feed_mm_min: center_feed,
        contour_to_center_multiplier: multiplier,
        applied_multiplier: if input.input_reference == PlanarFeedReference::Contour {
            multiplier
        } else {
            1.0
        },
        input_reference: input.input_reference,
        side: input.side,
        max_feed_mm_min: input.max_feed_mm_min,
        within_feed_limit: center_feed <= input.max_feed_mm_min,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HelicalFeedInput {
    pub feed_mm_min: f64,
    pub input_reference: HelicalFeedReference,
    pub contour_diameter_mm: f64,
    pub cutter_diameter_mm: f64,
    pub side: Side,
    /// Signed axial travel per complete path orbit, not per spindle revolution.
    pub axial_pitch_mm_per_orbit: f64,
    pub max_feed_mm_min: f64,
    #[serde(default)]
    pub max_axial_feed_mm_min: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HelicalFeedResult {
    pub contour_diameter_mm: f64,
    pub tool_center_diameter_mm: f64,
    pub axial_pitch_mm_per_orbit: f64,
    pub input_reference: HelicalFeedReference,
    pub side: Side,
    pub contour_xy_feed_mm_min: f64,
    pub contour_3d_feed_mm_min: f64,
    pub tool_center_xy_feed_mm_min: f64,
    pub tool_center_3d_feed_mm_min: f64,
    pub axial_feed_mm_min: f64,
    pub orbit_time_min: f64,
    pub applied_multiplier: f64,
    pub max_feed_mm_min: f64,
    pub within_feed_limit: bool,
    pub max_axial_feed_mm_min: Option<f64>,
    pub within_axial_feed_limit: Option<bool>,
}
pub fn helical_circular_feed(input: &HelicalFeedInput) -> Result<HelicalFeedResult, FeedsError> {
    if !input.axial_pitch_mm_per_orbit.is_finite() {
        return Err(FeedsError::new("axial_pitch_mm_per_orbit must be finite"));
    }
    if input
        .max_axial_feed_mm_min
        .is_some_and(|value| !value.is_finite() || value <= 0.0)
    {
        return Err(FeedsError::new(
            "max_axial_feed_mm_min must be finite and positive",
        ));
    }
    let planar = planar_circular_feed(&PlanarFeedInput {
        feed_mm_min: input.feed_mm_min,
        input_reference: PlanarFeedReference::ToolCenter,
        contour_diameter_mm: input.contour_diameter_mm,
        cutter_diameter_mm: input.cutter_diameter_mm,
        side: input.side,
        max_feed_mm_min: input.max_feed_mm_min,
    })?;
    let contour_xy = PI * input.contour_diameter_mm;
    let center_xy = PI * planar.tool_center_diameter_mm;
    let pitch = input.axial_pitch_mm_per_orbit;
    let lengths = [
        contour_xy,
        contour_xy.hypot(pitch),
        center_xy,
        center_xy.hypot(pitch),
    ];
    let slot = match input.input_reference {
        HelicalFeedReference::ContourXy => 0,
        HelicalFeedReference::Contour3d => 1,
        HelicalFeedReference::ToolCenterXy => 2,
        HelicalFeedReference::ToolCenter3d => 3,
    };
    if lengths
        .iter()
        .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return Err(FeedsError::new(
            "helical feed conversion is outside the finite numeric range",
        ));
    }
    let orbit_time = lengths[slot] / input.feed_mm_min;
    if !orbit_time.is_finite() || orbit_time <= 0.0 {
        return Err(FeedsError::new(
            "helical feed conversion is outside the finite numeric range",
        ));
    }
    let feeds: [f64; 4] = std::array::from_fn(|index| {
        if index == slot {
            input.feed_mm_min
        } else {
            lengths[index] / orbit_time
        }
    });
    let axial = pitch / orbit_time;
    let multiplier = feeds[3] / input.feed_mm_min;
    if feeds
        .iter()
        .chain([&multiplier])
        .any(|value| !value.is_finite() || *value <= 0.0)
        || !axial.is_finite()
        || (pitch != 0.0 && axial == 0.0)
    {
        return Err(FeedsError::new(
            "helical feed conversion is outside the finite numeric range",
        ));
    }
    Ok(HelicalFeedResult {
        contour_diameter_mm: input.contour_diameter_mm,
        tool_center_diameter_mm: planar.tool_center_diameter_mm,
        axial_pitch_mm_per_orbit: pitch,
        input_reference: input.input_reference,
        side: input.side,
        contour_xy_feed_mm_min: feeds[0],
        contour_3d_feed_mm_min: feeds[1],
        tool_center_xy_feed_mm_min: feeds[2],
        tool_center_3d_feed_mm_min: feeds[3],
        axial_feed_mm_min: axial,
        orbit_time_min: orbit_time,
        applied_multiplier: multiplier,
        max_feed_mm_min: input.max_feed_mm_min,
        within_feed_limit: feeds[3] <= input.max_feed_mm_min,
        max_axial_feed_mm_min: input.max_axial_feed_mm_min,
        within_axial_feed_limit: input.max_axial_feed_mm_min.map(|cap| axial.abs() <= cap),
    })
}
