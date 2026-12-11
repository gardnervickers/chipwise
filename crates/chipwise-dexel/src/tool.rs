//! Tool geometry in axial coordinates measured up from the programmed tip.

use std::fmt;

use chipwise_cutter::{Assembly, BandSurface, ComponentKind, Profile, SegmentRole};
use serde::{Deserialize, Serialize};

use crate::stock::planning::{ProfileSlab, SlabRadius};

/// Named simulator tool envelope.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Flat,
    Ball,
    Bullnose,
    Drill,
    Chamfer,
    Tap,
    /// Circle-segment tool, with the assembled meridian in [Tool::revolved].
    Barrel,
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
    /// Complete meridian and component identity for tools using exact profile replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revolved: Option<RevolvedTool>,
}

/// Exact assembled profile, with a physical component for each meridian segment.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct RevolvedTool {
    profile: Profile,
    components: Vec<ComponentKind>,
}

/// Geometry a revolved simulator tool cannot sweep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileReplayError {
    /// The wire profile must have a component for every meridian segment.
    ComponentCount {
        /// Length of the meridian segment array.
        segments: usize,
        /// Length of the parallel component array.
        components: usize,
    },
    /// An inner circle branch gives a non-convex slab.
    InnerArc {
        /// Zero-based meridian segment index.
        segment: usize,
    },
    /// The assembly must have an active volumetric cutting surface.
    NoCuttingSlab,
}

impl fmt::Display for ProfileReplayError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ComponentCount {
                segments,
                components,
            } => write!(
                formatter,
                "The revolved tool has {segments} profile segments and {components} component IDs"
            ),
            Self::InnerArc { segment } => write!(
                formatter,
                "Profile segment {segment} is an inner arc and requires a non-convex sweep"
            ),
            Self::NoCuttingSlab => {
                formatter.write_str("The revolved tool has no volumetric cutting layer")
            }
        }
    }
}

impl std::error::Error for ProfileReplayError {}

impl From<&Assembly> for RevolvedTool {
    fn from(assembly: &Assembly) -> Self {
        Self {
            profile: assembly.profile().clone(),
            components: assembly
                .components()
                .iter()
                .flat_map(|component| std::iter::repeat_n(component.kind, component.segments.len()))
                .collect(),
        }
    }
}

impl RevolvedTool {
    /// Assembled meridian carried by the simulator and serialized to playback clients.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Convert a convex-arc meridian to filled axial slabs with exact radial laws.
    ///
    /// A shared cap belongs to each adjacent slab. Radial surfaces have no
    /// volume of their own. Concave arcs require a separate sweep model.
    pub fn slabs(&self) -> Result<Vec<ProfileSlab>, ProfileReplayError> {
        if self.components.len() != self.profile.segments().len() {
            return Err(ProfileReplayError::ComponentCount {
                segments: self.profile.segments().len(),
                components: self.components.len(),
            });
        }
        let mut slabs = Vec::new();
        for (index, ((band, segment), kind)) in self
            .profile
            .bands()
            .into_iter()
            .zip(self.profile.segments())
            .zip(&self.components)
            .enumerate()
        {
            let component = if band.role == SegmentRole::Cutting {
                Component::Cutter
            } else if matches!(kind, ComponentKind::Holder | ComponentKind::SpindleNose) {
                Component::Holder
            } else {
                Component::Shank
            };
            let (z_low, z_high) = (segment.start().z, segment.end().z);
            let radius = match band.surface {
                BandSurface::Disc { .. } => continue,
                BandSurface::Cylinder { r, .. } => SlabRadius::Linear { low: r, high: r },
                BandSurface::Cone { r_low, r_high, .. } => SlabRadius::Linear {
                    low: r_low,
                    high: r_high,
                },
                BandSurface::Sphere {
                    center_z, radius, ..
                } => SlabRadius::Sphere { radius, center_z },
                BandSurface::Torus {
                    center_z,
                    radius,
                    outer: true,
                    ..
                } => SlabRadius::Circular {
                    center_z,
                    radius,
                    radius_at_low: segment.start().r,
                },
                BandSurface::Torus { outer: false, .. } => {
                    return Err(ProfileReplayError::InnerArc { segment: index });
                }
            };
            slabs.push(ProfileSlab {
                z: [z_low, z_high],
                radius,
                component,
            });
        }
        if !slabs.iter().any(|slab| slab.component == Component::Cutter) {
            return Err(ProfileReplayError::NoCuttingSlab);
        }
        Ok(slabs)
    }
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
    Circular(CircularRadius),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CircularRadius {
    pub center_z: f64,
    pub radius: f64,
    z_low: f64,
    radius_at_low: f64,
    low_chord: f64,
}

impl CircularRadius {
    pub(crate) fn parameters(self) -> [f64; 5] {
        let Self {
            center_z,
            radius,
            z_low,
            radius_at_low,
            low_chord,
        } = self;
        [center_z, radius, z_low, radius_at_low, low_chord]
    }

    pub fn new(center_z: f64, radius: f64, z_low: f64, radius_at_low: f64) -> Self {
        Self {
            center_z,
            radius,
            z_low,
            radius_at_low,
            low_chord: Self::chord(radius, z_low - center_z),
        }
    }

    fn chord(radius: f64, u: f64) -> f64 {
        let u = u.abs().min(radius);
        (radius - u).sqrt() * radius.sqrt() * (1.0 + u / radius).sqrt()
    }

    pub fn at(self, z: f64) -> f64 {
        let u = z - self.center_z;
        let denominator = Self::chord(self.radius, u) + self.low_chord;
        self.radial_difference(z, u, denominator)
    }

    pub fn padded_at(self, z: f64, pad: f64) -> f64 {
        if pad == 0.0 {
            return self.at(z);
        }
        let u = z - self.center_z;
        let denominator = Self::chord(self.radius + pad, u) + self.low_chord;
        if denominator == 0.0 {
            return self.radius_at_low;
        }
        self.radial_difference(z, u, denominator)
            + (pad / denominator) * self.radius
            + (pad / denominator) * (self.radius + pad)
    }

    fn radial_difference(self, z: f64, u: f64, denominator: f64) -> f64 {
        if denominator == 0.0 {
            return self.radius_at_low;
        }
        // Difference of two radial chords. This avoids subtracting the flank
        // radius from a large oppositely signed meridian center.
        self.radius_at_low - ((z - self.z_low) / denominator) * (u + (self.z_low - self.center_z))
    }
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
        let barrel = if tool.kind == LibraryKind::BarrelEndmill {
            Some(geometry.barrel_diameters().ok()?)
        } else {
            None
        };
        let nominal_diameter = barrel
            .map(|dimensions| dimensions.maximum)
            .or(geometry.diameter)?;
        if nominal_diameter <= 0.0 || !nominal_diameter.is_finite() {
            return None;
        }
        let (kind, diameter) = match tool.kind {
            LibraryKind::BallEndmill => (ToolKind::Ball, nominal_diameter),
            LibraryKind::BullnoseEndmill => (ToolKind::Bullnose, nominal_diameter),
            LibraryKind::BarrelEndmill => (ToolKind::Barrel, nominal_diameter),
            LibraryKind::Drill => (ToolKind::Drill, nominal_diameter),
            LibraryKind::ChamferMill | LibraryKind::SpotDrill | LibraryKind::Countersink => {
                (ToolKind::Chamfer, nominal_diameter)
            }
            // Replay the tap's major cutting envelope when the catalog has
            // no explicit replay diameter, matching the native cutter.
            LibraryKind::Tap => (
                ToolKind::Tap,
                geometry.tip_diameter.unwrap_or(nominal_diameter),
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
        let holder = holder.or_else(|| tool.inline_holder());
        let assembly = if kind == ToolKind::Barrel {
            Some(Assembly::from_tool(tool, holder).ok()?.assembly)
        } else {
            None
        };
        let flute_length = geometry.flute_length?;
        let stickout = assembly
            .as_ref()
            .map(Assembly::stickout)
            .or(tool.stickout)?;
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
            gauge_length: Some(assembly.as_ref().map_or_else(
                || {
                    gauge_length.unwrap_or_else(|| {
                        stickout + holder.iter().map(|segment| segment.length).sum::<f64>()
                    })
                },
                Assembly::gauge_length,
            )),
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
            tip_diameter: barrel
                .map(|dimensions| dimensions.tip)
                .or(geometry.tip_diameter)
                .unwrap_or_default(),
            neck_diameter: geometry.neck_diameter,
            neck_length: geometry.neck_length,
            revolved: assembly.as_ref().map(RevolvedTool::from),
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

    /// How far each layer the kernel sweeps reaches from the tip, from the
    /// tip up.
    pub fn layer_reaches(&self) -> Result<Vec<f64>, String> {
        Ok(self
            .layers()?
            .iter()
            .map(|layer| layer.high + layer.max_radius)
            .collect())
    }

    pub(crate) fn layers(&self) -> Result<Vec<Layer>, String> {
        if self.kind == ToolKind::Barrel {
            return self
                .revolved
                .as_ref()
                .ok_or_else(|| "The barrel tool needs a revolved assembly".to_owned())
                .and_then(|tool| tool.slabs().map_err(|error| error.to_string()))
                .and_then(|slabs| slabs.into_iter().map(ProfileSlab::layer).collect())
                .map_err(|error| format!("Tool {}: {error}", self.id));
        }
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
                let corner = self.corner_radius.clamp(0.0, radius);
                if corner > 0.0 {
                    layers.push(
                        ProfileSlab {
                            z: [0.0, corner.min(top)],
                            radius: SlabRadius::Circular {
                                center_z: corner,
                                radius: corner,
                                radius_at_low: radius - corner,
                            },
                            component: Component::Cutter,
                        }
                        .layer()?,
                    );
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
            ToolKind::Barrel => {}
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
