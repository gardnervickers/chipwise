//! Tool geometry in axial coordinates measured up from the programmed tip.

use std::fmt;

use chipwise_cutter::{
    Assembly, AssemblyGeometry, BandSurface, ComponentKind, Cutter, CutterShape, Profile,
    SegmentRole,
};
use serde::{Deserialize, Serialize};

use crate::stock::planning::{ProfileSlab, SlabRadius};

/// A simulated tool: the shared `chipwise-cutter` assembly meridian with a
/// physical component for each segment, placed by its tip-to-gauge length.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub id: String,
    pub number: u32,
    /// Largest cutting diameter, for display and reach estimates.
    pub diameter: f64,
    pub stickout: f64,
    pub gauge_length: f64,
    pub revolved: RevolvedTool,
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
    /// The assembly must have an active volumetric cutting surface.
    NoCuttingSlab,
    /// A concave meridian exceeds the allowed layer count or numeric precision.
    ConcaveResolution,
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
            Self::ConcaveResolution => formatter.write_str(
                "The simulator cannot meet the chord error bound on this concave profile",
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

    /// Convert the meridian to filled axial slabs with exact radial laws.
    ///
    /// A shared cap belongs to each adjacent slab. Radial surfaces have no
    /// volume of their own. A concave arc has no convex slab, so it becomes
    /// chords through points on the arc, at most [CONCAVE_CHORD_ERROR] outside
    /// it. Collinear slabs of one component merge into one.
    pub fn slabs(&self) -> Result<Vec<ProfileSlab>, ProfileReplayError> {
        self.slabs_with_bound().map(|(slabs, _)| slabs)
    }

    /// The same layers and their meridian chord error bound in millimetres.
    /// Planning offsets cutting layers by this much to avoid overclaiming removal.
    pub fn slabs_with_bound(&self) -> Result<(Vec<ProfileSlab>, f64), ProfileReplayError> {
        let mut bound = 0.0;
        if self.components.len() != self.profile.segments().len() {
            return Err(ProfileReplayError::ComponentCount {
                segments: self.profile.segments().len(),
                components: self.components.len(),
            });
        }
        let mut slabs: Vec<ProfileSlab> = Vec::new();
        let mut push = |slab: ProfileSlab| {
            if let Some(last) = slabs.last_mut()
                && let (
                    SlabRadius::Linear { low, high },
                    SlabRadius::Linear {
                        low: next_low,
                        high: next_high,
                    },
                ) = (last.radius, slab.radius)
                && last.component == slab.component
                && last.z[1] == slab.z[0]
                && high == next_low
                && ((high - low) / (last.z[1] - last.z[0])
                    - (next_high - next_low) / (slab.z[1] - slab.z[0]))
                    .abs()
                    <= 1e-12
            {
                last.z[1] = slab.z[1];
                last.radius = SlabRadius::Linear {
                    low,
                    high: next_high,
                };
                return;
            }
            slabs.push(slab);
        };
        for ((band, segment), kind) in self
            .profile
            .bands()
            .into_iter()
            .zip(self.profile.segments())
            .zip(&self.components)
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
                BandSurface::Torus {
                    center_r,
                    center_z,
                    radius,
                    outer: false,
                    ..
                } => {
                    bound = CONCAVE_CHORD_ERROR;
                    // Points on the arc, evenly spaced in meridian angle.
                    // A chord of angle `step` sits `radius * (1 - cos(step / 2))`
                    // outside the concave arc.
                    let angle =
                        |z: f64| chipwise_trig::asin(((z - center_z) / radius).clamp(-1.0, 1.0));
                    let (first, last) = (angle(z_low), angle(z_high));
                    let step = 2.0
                        * chipwise_trig::acos(
                            (1.0 - CONCAVE_CHORD_ERROR / radius).clamp(-1.0, 1.0),
                        );
                    // Capping the count would let the actual chord error
                    // exceed the bound charged to the planning operation.
                    let count = ((last - first) / step).ceil();
                    if !(1.0..=4096.0).contains(&count) {
                        return Err(ProfileReplayError::ConcaveResolution);
                    }
                    let count = count as usize;
                    let mut low = (z_low, segment.start().r);
                    for index in 1..=count {
                        let high = if index == count {
                            (z_high, segment.end().r)
                        } else {
                            let (sin, cos) = chipwise_trig::sin_cos(
                                first + (last - first) * index as f64 / count as f64,
                            );
                            (center_z + radius * sin, (center_r - radius * cos).max(0.0))
                        };
                        if high.0 <= low.0 {
                            return Err(ProfileReplayError::ConcaveResolution);
                        }
                        push(ProfileSlab {
                            z: [low.0, high.0],
                            radius: SlabRadius::Linear {
                                low: low.1,
                                high: high.1,
                            },
                            component,
                        });
                        low = high;
                    }
                    continue;
                }
            };
            push(ProfileSlab {
                z: [z_low, z_high],
                radius,
                component,
            });
        }
        if !slabs.iter().any(|slab| slab.component == Component::Cutter) {
            return Err(ProfileReplayError::NoCuttingSlab);
        }
        Ok((slabs, bound))
    }
}

/// Largest distance a chord of a concave meridian arc lies outside the arc.
pub const CONCAVE_CHORD_ERROR: f64 = 2e-3;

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

impl Tool {
    /// The simulated tool for an assembly mapped by `chipwise-cutter`.
    pub fn from_assembly(number: u32, assembly: &Assembly) -> Self {
        Self {
            id: format!("T{number}"),
            number,
            diameter: 2.0 * assembly.cutter().profile().max_radius(),
            stickout: assembly.stickout(),
            gauge_length: assembly.gauge_length(),
            revolved: RevolvedTool::from(assembly),
        }
    }

    /// Map a catalog tool and its holder (or its inline holder) through
    /// `chipwise-cutter`, the same model the planners use.
    pub fn from_definition(
        number: u32,
        tool: &chipwise_tools::Tool,
        holder: Option<&chipwise_tools::Holder>,
    ) -> Result<Self, String> {
        Assembly::from_tool(tool, holder)
            .map(|mapped| Self::from_assembly(number, &mapped.assembly))
            .map_err(|error| format!("Tool T{number}: {error}"))
    }

    /// A cutter on a plain shank in cylindrical holder sections, each a
    /// diameter and length from the holder face up, gauged at the top.
    pub fn from_shape(
        number: u32,
        shape: CutterShape,
        flute_length: f64,
        stickout: f64,
        shank_diameter: f64,
        holder: &[(f64, f64)],
    ) -> Result<Self, String> {
        let cutter = Cutter::new(shape, flute_length).map_err(|error| error.to_string())?;
        let geometry = AssemblyGeometry {
            stickout,
            shank_diameter,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        };
        let holder = (!holder.is_empty()).then(|| chipwise_tools::Holder {
            segments: holder
                .iter()
                .map(|&(diameter, height)| chipwise_tools::HolderSegment {
                    lower_diameter: diameter,
                    upper_diameter: diameter,
                    height,
                })
                .collect(),
            ..Default::default()
        });
        Assembly::new(cutter, geometry, holder.as_ref())
            .map(|assembly| Self::from_assembly(number, &assembly))
            .map_err(|error| error.to_string())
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
        self.revolved
            .slabs()
            .map_err(|error| error.to_string())
            .and_then(|slabs| slabs.into_iter().map(ProfileSlab::layer).collect())
            .map_err(|error| format!("Tool {}: {error}", self.id))
    }
}
