//! Tool geometry in axial coordinates measured up from the programmed tip.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Flat,
    Ball,
    Bullnose,
    Drill,
    Chamfer,
    Tap,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub id: String,
    pub number: u32,
    pub kind: ToolKind,
    pub diameter: f64,
    pub corner_radius: f64,
    pub flute_length: f64,
    pub stickout: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gauge_length: Option<f64>,
    pub shank_diameter: f64,
    pub holder: Vec<HolderSegment>,
    #[serde(default = "point_angle", skip_serializing)]
    pub tip_angle: f64,
    #[serde(default, skip_serializing)]
    pub tip_diameter: f64,
    #[serde(default, skip_serializing)]
    pub neck_diameter: Option<f64>,
    #[serde(default, skip_serializing)]
    pub neck_length: Option<f64>,
}

fn point_angle() -> f64 {
    118.0
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct HolderSegment {
    pub diameter: f64,
    pub length: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Component {
    Cutter,
    Shank,
    Holder,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Radius {
    Linear { at_low: f64, slope: f64 },
    Sphere { radius: f64, center: f64 },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layer {
    pub low: f64,
    pub high: f64,
    pub radius: Radius,
    pub max_radius: f64,
    pub component: Component,
}

impl Layer {
    fn taper(low: f64, high: f64, small: f64, large: f64, component: Component) -> Self {
        Self {
            low,
            high,
            radius: Radius::Linear {
                at_low: small,
                slope: (large - small) / (high - low),
            },
            max_radius: small.max(large),
            component,
        }
    }
}

impl Tool {
    pub fn from_definition(
        number: u32,
        tool: &chipwise_tools::Tool,
        holder: Option<&chipwise_tools::Holder>,
    ) -> Option<Self> {
        use chipwise_tools::ToolKind as LibraryKind;
        let geometry = &tool.geometry;
        let nominal_diameter = geometry.diameter?;
        if nominal_diameter <= 0.0 || !nominal_diameter.is_finite() {
            return None;
        }
        let (kind, diameter) = match tool.kind {
            LibraryKind::BallEndmill => (ToolKind::Ball, nominal_diameter),
            LibraryKind::BullnoseEndmill => (ToolKind::Bullnose, nominal_diameter),
            LibraryKind::Drill => (ToolKind::Drill, nominal_diameter),
            LibraryKind::ChamferMill | LibraryKind::SpotDrill | LibraryKind::Countersink => {
                (ToolKind::Chamfer, nominal_diameter)
            }
            LibraryKind::Tap => (
                ToolKind::Tap,
                geometry.tip_diameter.or_else(|| {
                    geometry
                        .pitch
                        .map(|pitch| (10.0 * (nominal_diameter - pitch)).round() / 10.0)
                })?,
            ),
            LibraryKind::FlatEndmill
            | LibraryKind::SingleFluteEndmill
            | LibraryKind::FaceMill
            | LibraryKind::Reamer
            | LibraryKind::BoringBar
            | LibraryKind::Counterbore
            | LibraryKind::ThreadMill => (ToolKind::Flat, nominal_diameter),
            _ => return None,
        };
        let flute_length = geometry.flute_length?;
        let stickout = tool.stickout?;
        let holder = holder.or_else(|| tool.inline_holder());
        let gauge_length = tool
            .assembly_gauge_length(holder)
            .filter(|length| length.is_finite() && *length >= stickout);
        let holder: Vec<_> = holder
            .into_iter()
            .flat_map(|holder| &holder.segments)
            .map(|segment| HolderSegment {
                diameter: segment.lower_diameter.max(segment.upper_diameter),
                length: segment.height,
            })
            .collect();
        Some(Self {
            id: format!("T{number}"),
            number,
            kind,
            diameter,
            corner_radius: geometry.corner_radius.unwrap_or_default(),
            flute_length,
            stickout,
            gauge_length: Some(gauge_length.unwrap_or_else(|| {
                stickout + holder.iter().map(|segment| segment.length).sum::<f64>()
            })),
            shank_diameter: geometry.shank_diameter.unwrap_or(nominal_diameter),
            holder,
            tip_angle: geometry
                .tip_angle
                .or(geometry.taper_angle)
                .unwrap_or_else(|| {
                    if kind == ToolKind::Chamfer {
                        90.
                    } else {
                        point_angle()
                    }
                }),
            tip_diameter: geometry.tip_diameter.unwrap_or_default(),
            neck_diameter: geometry.neck_diameter,
            neck_length: geometry.neck_length,
        })
    }

    /// Tip-to-gauge distance. When it has not been measured, use the total
    /// modeled length of the exposed cutter and its holder.
    pub fn effective_gauge_length(&self) -> f64 {
        self.gauge_length
            .filter(|length| length.is_finite() && *length >= self.stickout)
            .unwrap_or_else(|| {
                self.stickout
                    + self
                        .holder
                        .iter()
                        .map(|segment| segment.length)
                        .sum::<f64>()
            })
    }

    pub(crate) fn layers(&self) -> Result<Vec<Layer>, String> {
        if [
            self.diameter,
            self.flute_length,
            self.stickout,
            self.shank_diameter,
        ]
        .into_iter()
        .any(|value| !value.is_finite() || value <= 0.0)
            || self.holder.iter().any(|segment| {
                [segment.diameter, segment.length]
                    .into_iter()
                    .any(|value| !value.is_finite() || value <= 0.0)
            })
            || !self.corner_radius.is_finite()
            || !self.tip_diameter.is_finite()
            || matches!(self.kind, ToolKind::Drill | ToolKind::Chamfer)
                && (!self.tip_angle.is_finite() || self.tip_angle <= 0.0 || self.tip_angle > 180.0)
        {
            return Err(format!("Invalid simulator geometry for {}", self.id));
        }
        let radius = self.diameter / 2.0;
        let top = self.flute_length.min(self.stickout);
        let mut layers = Vec::new();
        let add = |layers: &mut Vec<_>, low, high, small, large| {
            if high > low {
                layers.push(Layer::taper(low, high, small, large, Component::Cutter));
            }
        };
        match self.kind {
            ToolKind::Flat | ToolKind::Tap => add(&mut layers, 0.0, top, radius, radius),
            ToolKind::Ball => {
                layers.push(Layer {
                    low: 0.0,
                    high: radius.min(top),
                    radius: Radius::Sphere {
                        radius,
                        center: radius,
                    },
                    max_radius: radius,
                    component: Component::Cutter,
                });
                add(&mut layers, radius, top, radius, radius);
            }
            ToolKind::Bullnose => {
                // Approximate the corner's quarter circle by inscribed frusta.
                // The chord deviation is less than 0.002 mm for a 4 mm corner.
                let corner = self.corner_radius.clamp(0.0, radius);
                let mut last = (0.0, radius - corner);
                for index in 1..=32 {
                    let angle = f64::from(index) * std::f64::consts::FRAC_PI_2 / 32.0;
                    let next = (
                        corner * (1.0 - angle.cos()),
                        radius - corner + corner * angle.sin(),
                    );
                    let fraction = if next.0 > top {
                        (top - last.0) / (next.0 - last.0)
                    } else {
                        1.0
                    };
                    add(
                        &mut layers,
                        last.0,
                        next.0.min(top),
                        last.1,
                        last.1 + fraction * (next.1 - last.1),
                    );
                    last = next;
                    if next.0 >= top {
                        break;
                    }
                }
                add(&mut layers, corner, top, radius, radius);
            }
            ToolKind::Drill | ToolKind::Chamfer => {
                let tip_radius = (self.tip_diameter / 2.0).clamp(0.0, radius);
                let slope = (self.tip_angle.to_radians() / 2.0).tan();
                let cone = (radius - tip_radius) / slope;
                add(
                    &mut layers,
                    0.0,
                    cone.min(top),
                    tip_radius,
                    tip_radius + cone.min(top) * slope,
                );
                add(&mut layers, cone, top, radius, radius);
            }
        }
        let mut shank_start = top;
        if let Some((diameter, length)) = self.neck_diameter.zip(self.neck_length) {
            if !diameter.is_finite() || diameter <= 0.0 || !length.is_finite() || length <= 0.0 {
                return Err(format!("Invalid simulator neck geometry for {}", self.id));
            }
            shank_start = self.stickout.min(top + length);
            if shank_start > top {
                layers.push(Layer::taper(
                    top,
                    shank_start,
                    diameter / 2.0,
                    diameter / 2.0,
                    Component::Shank,
                ));
            }
        }
        if self.stickout > shank_start {
            layers.push(Layer::taper(
                shank_start,
                self.stickout,
                self.shank_diameter / 2.0,
                self.shank_diameter / 2.0,
                Component::Shank,
            ));
        }
        let mut z = self.stickout;
        for segment in &self.holder {
            layers.push(Layer::taper(
                z,
                z + segment.length,
                segment.diameter / 2.0,
                segment.diameter / 2.0,
                Component::Holder,
            ));
            z += segment.length;
        }
        Ok(layers)
    }
}
