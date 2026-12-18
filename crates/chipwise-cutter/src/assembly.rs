use chipwise_tools::Holder;
use serde::{Deserialize, Serialize};

use crate::{
    Band, BoundingCylinder, Cutter, CutterError, Profile, ProfilePoint, ProfileSegment, SegmentRole,
};

/// A coaxial cylinder specified by its diameter and axial length, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxialCylinder {
    /// Cylinder diameter.
    pub diameter: f64,
    /// Cylinder length toward the spindle.
    pub length: f64,
}

/// Dimensions that place the cutter and other components in the tool frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssemblyGeometry {
    /// Height of the holder face measured from the programmed tip.
    pub stickout: f64,
    /// Diameter of the shank between the cutter or neck and the holder face.
    pub shank_diameter: f64,
    /// Reduced cylinder immediately above the cutter profile, if present.
    pub neck: Option<AxialCylinder>,
    /// Tip-to-gauge distance. Defaults to the holder gauge height when supplied,
    /// or the end of the modeled stack.
    pub gauge_length: Option<f64>,
    /// Spindle cylinder starting at the gauge line, if modeled.
    pub spindle_nose: Option<AxialCylinder>,
}

/// Identity of the part of the assembly that contributes a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentKind {
    /// Cutting tool body, which may itself have non-cutting surfaces.
    Cutter,
    /// Reduced neck above the cutter body.
    Neck,
    /// Exposed shank up to the holder face.
    Shank,
    /// Tool holder extending upward from the holder face.
    Holder,
    /// Optional spindle nose extending upward from the gauge line.
    SpindleNose,
}

/// An ordered run of exposed segments with the same component kind and role.
///
/// Coordinates are in the assembly's tip frame. Shared internal interfaces are
/// omitted. A radial step belongs to the part whose surface exposes the step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Component {
    /// Physical component that contributes the exposed surfaces.
    pub kind: ComponentKind,
    /// Cutting classification of every segment in the run.
    pub role: SegmentRole,
    /// Exterior profile segments in ascending axial order.
    pub segments: Vec<ProfileSegment>,
}

/// A dimensional conflict or omission found while assembling the profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssemblyIssue {
    /// The modeled cutting length extends into the holder.
    FluteExceedsStickout {
        /// Specified flute length, in millimetres.
        flute_length: f64,
        /// Height of the holder face, in millimetres.
        stickout: f64,
    },
    /// The cutter body extends into the holder and was clipped at its face.
    CutterExceedsStickout {
        /// Nominal height of the cutter body.
        cutter_top: f64,
        /// Height of the holder face.
        stickout: f64,
    },
    /// The requested neck length does not fit below the holder face.
    NeckExceedsStickout {
        /// Requested height of the neck's upper end.
        neck_top: f64,
        /// Height of the holder face.
        stickout: f64,
    },
    /// The neck diameter exceeds the adjacent nominal shank diameter.
    NeckWiderThanShank {
        /// Specified neck diameter.
        neck_diameter: f64,
        /// Specified shank diameter.
        shank_diameter: f64,
    },
    /// The holder face is smaller than the tool section it clamps.
    HolderNarrowerThanTool {
        /// Lower diameter of the first holder segment.
        holder_diameter: f64,
        /// Diameter of the tool at the holder face.
        tool_diameter: f64,
    },
    /// The selected holder has no collision envelope.
    EmptyHolder,
    /// A holder segment extends above the stated gauge line.
    HolderAboveGauge {
        /// Modeled top of the holder stack.
        holder_top: f64,
        /// Specified gauge height.
        gauge_length: f64,
    },
    /// The modeled body ends below the gauge line where the spindle begins.
    GapBelowSpindle {
        /// Top of the modeled tool and holder.
        assembly_top: f64,
        /// Height of the spindle nose's lower face.
        gauge_length: f64,
    },
}

/// Coaxial union of a cutter and its attached components.
///
/// The merged profile is cached and rebuilt from the assembly dimensions on
/// deserialization so its cutting roles and component boundaries stay in sync.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "AssemblyDefinition")]
pub struct Assembly {
    cutter: Cutter,
    geometry: AssemblyGeometry,
    holder: Option<Holder>,
    #[serde(skip_serializing)]
    components: Vec<Component>,
    #[serde(skip_serializing)]
    profile: Profile,
    #[serde(skip_serializing)]
    gauge_length: f64,
    #[serde(skip_serializing)]
    issues: Vec<AssemblyIssue>,
}

#[derive(Deserialize)]
struct AssemblyDefinition {
    cutter: Cutter,
    geometry: AssemblyGeometry,
    holder: Option<Holder>,
}

impl TryFrom<AssemblyDefinition> for Assembly {
    type Error = CutterError;

    fn try_from(definition: AssemblyDefinition) -> Result<Self, Self::Error> {
        Self::new(
            definition.cutter,
            definition.geometry,
            definition.holder.as_ref(),
        )
    }
}

impl Assembly {
    /// Builds cutter, optional neck, shank, holder, and spindle nose in tip order.
    ///
    /// Material below the holder face is clipped there, with conflicts available
    /// via [`Self::check`]. A holder is stacked using [`Holder::envelope`]. When a
    /// spindle nose is present, its gauge line must be at or above the modeled
    /// end of the holder. A gap leaves the axial interval without positive-radius material.
    pub fn new(
        cutter: Cutter,
        geometry: AssemblyGeometry,
        holder: Option<&Holder>,
    ) -> Result<Self, CutterError> {
        let AssemblyGeometry {
            stickout,
            shank_diameter,
            neck,
            gauge_length,
            spindle_nose,
        } = geometry;
        positive(stickout, "stickout")?;
        positive(shank_diameter, "geometry.shank_diameter")?;
        if let Some(neck) = neck {
            positive(neck.diameter, "geometry.neck_diameter")?;
            positive(neck.length, "geometry.neck_length")?;
        }
        if let Some(nose) = spindle_nose {
            positive(nose.diameter, "spindle_nose.diameter")?;
            positive(nose.length, "spindle_nose.length")?;
        }
        if let Some(gauge_length) = gauge_length {
            positive(gauge_length, "gauge_length")?;
            if gauge_length < stickout {
                return Err(invalid(
                    "gauge_length",
                    "The gauge line is below the holder face.",
                ));
            }
        }

        let cutter_top = cutter.profile().z_range().1;
        let mut issues = Vec::new();
        if cutter.flute_length() > stickout {
            issues.push(AssemblyIssue::FluteExceedsStickout {
                flute_length: cutter.flute_length(),
                stickout,
            });
        }
        if cutter_top > stickout {
            issues.push(AssemblyIssue::CutterExceedsStickout {
                cutter_top,
                stickout,
            });
        }
        let mut stack = Stack::cutter(cutter.profile(), stickout);
        if let Some(neck) = neck {
            let neck_top = height_above(cutter_top, neck.length, "geometry.neck_length")?;
            if neck_top > stickout {
                issues.push(AssemblyIssue::NeckExceedsStickout { neck_top, stickout });
            }
            if neck.diameter > shank_diameter {
                issues.push(AssemblyIssue::NeckWiderThanShank {
                    neck_diameter: neck.diameter,
                    shank_diameter,
                });
            }
            stack.cylinder(
                ComponentKind::Neck,
                neck.diameter / 2.0,
                neck_top.min(stickout),
            );
        }
        stack.cylinder(ComponentKind::Shank, shank_diameter / 2.0, stickout);
        if let Some(holder) = holder {
            if let Some(face) = holder.segments.first() {
                let tool_diameter = 2.0 * stack.at.r;
                if face.lower_diameter < tool_diameter {
                    issues.push(AssemblyIssue::HolderNarrowerThanTool {
                        holder_diameter: face.lower_diameter,
                        tool_diameter,
                    });
                }
            } else {
                issues.push(AssemblyIssue::EmptyHolder);
            }
            stack.holder(holder, stickout)?;
        }
        let modeled_top = stack.at.z;
        let mut gauge_length = if let Some(explicit) = gauge_length {
            explicit
        } else if let Some(holder_gauge) = holder.and_then(|holder| holder.gauge_length) {
            let holder_gauge = positive(holder_gauge, "holder.gauge_length")?;
            height_above(stickout, holder_gauge, "holder.gauge_length")?
        } else {
            modeled_top
        };
        if modeled_top - gauge_length > 1e-9 {
            issues.push(AssemblyIssue::HolderAboveGauge {
                holder_top: modeled_top,
                gauge_length,
            });
            if spindle_nose.is_some() {
                return Err(invalid(
                    "gauge_length",
                    "The modeled holder extends into the spindle nose. Check the gauge length and the last holder segment.",
                ));
            }
        }
        if let Some(nose) = spindle_nose {
            // Treat equivalent gauge and holder heights within geometric join tolerance as one plane.
            if (modeled_top - gauge_length).abs() <= 1e-9 {
                gauge_length = modeled_top;
            }
            if gauge_length > modeled_top {
                issues.push(AssemblyIssue::GapBelowSpindle {
                    assembly_top: modeled_top,
                    gauge_length,
                });
                stack.join(ComponentKind::SpindleNose, 0.0);
                stack.line(
                    ComponentKind::SpindleNose,
                    ProfilePoint::new(0.0, gauge_length),
                );
            }
            let nose_top = height_above(gauge_length, nose.length, "spindle_nose.length")?;
            stack.cylinder(ComponentKind::SpindleNose, nose.diameter / 2.0, nose_top);
        }
        let (profile, components) = stack.finish()?;
        Ok(Self {
            cutter,
            geometry,
            holder: holder.cloned(),
            components,
            profile,
            gauge_length,
            issues,
        })
    }

    /// The standalone cutter before assembly clipping or attachment.
    pub fn cutter(&self) -> &Cutter {
        &self.cutter
    }

    /// Exposed component runs, ordered from the tip toward the spindle.
    pub fn components(&self) -> &[Component] {
        &self.components
    }

    /// Physical component of each segment of [Self::profile], in profile order.
    pub fn segment_components(&self) -> impl Iterator<Item = ComponentKind> + '_ {
        self.components()
            .iter()
            .flat_map(|component| std::iter::repeat_n(component.kind, component.segments.len()))
    }

    /// The axial height of the holder face above the tip.
    pub fn stickout(&self) -> f64 {
        self.geometry.stickout
    }

    /// The nominal distance from the programmed tip to the gauge line.
    pub fn gauge_length(&self) -> f64 {
        self.gauge_length
    }

    /// Largest assembly radius at `z`, including shoulders and end faces.
    pub fn radius_at(&self, z: f64) -> Option<f64> {
        self.profile.radius_at(z)
    }

    /// Conservative radial bounds for each exterior profile segment.
    pub fn bounding_cylinders(&self) -> Vec<BoundingCylinder> {
        self.profile.bounding_cylinders()
    }

    /// Merged, role-tagged exterior profile in the same tip frame as the cutter.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Exposed elementary surfaces marked non-cutting, in axial order.
    pub fn non_cutting_bands(&self) -> Vec<Band> {
        self.profile
            .bands()
            .into_iter()
            .filter(|band| band.role == SegmentRole::NonCutting)
            .collect()
    }

    /// First height where a non-cutting surface exceeds the exposed cutting radius.
    ///
    /// A crossing in a taper is solved by linear interpolation and a crossing
    /// in a circular band by circle intersection. If every component fits, the
    /// result is the end of the modeled assembly. A non-cutting-only tool has
    /// an opening radius of zero.
    pub fn reach(&self) -> f64 {
        let cutting_radius = self
            .bounding_cylinders()
            .iter()
            .filter(|bound| bound.role == SegmentRole::Cutting)
            .map(|bound| bound.r_max)
            .fold(0.0, f64::max);
        self.reach_to_radius(cutting_radius)
    }

    /// First non-cutting interference with a centered cylindrical opening.
    ///
    /// If there is no interference, returns the modeled axial extent. This
    /// includes the holder entry depth when the shank and neck fit entirely.
    pub fn reach_for_opening(&self, opening_diameter: f64) -> Result<f64, CutterError> {
        positive(opening_diameter, "opening_diameter")?;
        Ok(self.reach_to_radius(opening_diameter / 2.0))
    }

    fn reach_to_radius(&self, radius: f64) -> f64 {
        self.profile
            .segments()
            .iter()
            .zip(self.bounding_cylinders())
            .find_map(|(segment, bound)| {
                if bound.role == SegmentRole::Cutting || bound.r_max <= radius {
                    return None;
                }
                let start = segment.start();
                let end = segment.end();
                if start.r > radius || start.z == end.z {
                    return Some(start.z);
                }
                let z = match segment {
                    ProfileSegment::Line { .. } => {
                        start.z + (end.z - start.z) * ((radius - start.r) / (end.r - start.r))
                    }
                    ProfileSegment::Arc { center, ccw, .. } => {
                        let arc_radius = (start.r - center.r).hypot(start.z - center.z);
                        let radial_delta = (radius - center.r).abs();
                        let axial_delta = ((arc_radius - radial_delta).max(0.0)
                            * (arc_radius + radial_delta))
                            .sqrt();
                        center.z + if *ccw { -axial_delta } else { axial_delta }
                    }
                };
                Some(z.clamp(start.z, end.z))
            })
            .unwrap_or_else(|| self.profile.z_range().1)
    }

    /// Dimensional conflicts found while building this modeled assembly, in construction order.
    pub fn check(&self) -> &[AssemblyIssue] {
        &self.issues
    }
}

struct Stack {
    at: ProfilePoint,
    segments: Vec<(ComponentKind, ProfileSegment)>,
}

impl Stack {
    fn cutter(profile: &Profile, stickout: f64) -> Self {
        let mut stack = Self {
            at: ProfilePoint::new(0.0, profile.z_range().0),
            segments: Vec::new(),
        };
        for segment in profile.segments() {
            let start = segment.start();
            let end = segment.end();
            if end.z <= stickout {
                stack.push(ComponentKind::Cutter, *segment);
            } else {
                if start.z < stickout {
                    let end = ProfilePoint::new(segment.radius_at(stickout), stickout);
                    let clipped = match *segment {
                        ProfileSegment::Line { start, role, .. } => {
                            ProfileSegment::Line { start, end, role }
                        }
                        ProfileSegment::Arc {
                            start,
                            center,
                            ccw,
                            role,
                            ..
                        } => ProfileSegment::Arc {
                            start,
                            end,
                            center,
                            ccw,
                            role,
                        },
                    };
                    stack.push(ComponentKind::Cutter, clipped);
                }
                break;
            }
        }
        stack
    }

    fn push(&mut self, kind: ComponentKind, segment: ProfileSegment) {
        self.at = segment.end();
        self.segments.push((kind, segment));
    }

    fn line(&mut self, kind: ComponentKind, end: ProfilePoint) {
        if self.at != end {
            self.push(
                kind,
                ProfileSegment::Line {
                    start: self.at,
                    end,
                    role: SegmentRole::NonCutting,
                },
            );
        }
    }

    fn join(&mut self, kind: ComponentKind, r: f64) {
        // Trim covered portions of a previous terminal face before attaching
        // the next coaxial solid. Keep the role on the part of the face exposed.
        while let Some((previous_kind, ProfileSegment::Line { start, end, role })) =
            self.segments.last().copied()
        {
            if start.z != end.z || start.r <= end.r || r <= end.r {
                break;
            }
            self.segments.pop();
            self.at = start;
            if r < start.r {
                self.push(
                    previous_kind,
                    ProfileSegment::Line {
                        start,
                        end: ProfilePoint::new(r, end.z),
                        role,
                    },
                );
                return;
            }
        }
        let shoulder_kind = if r < self.at.r {
            self.segments.last().map_or(kind, |(previous, _)| *previous)
        } else {
            kind
        };
        self.line(shoulder_kind, ProfilePoint::new(r, self.at.z));
    }

    fn cylinder(&mut self, kind: ComponentKind, r: f64, z: f64) {
        if z > self.at.z {
            self.join(kind, r);
            self.line(kind, ProfilePoint::new(r, z));
        }
    }

    fn holder(&mut self, holder: &Holder, stickout: f64) -> Result<(), CutterError> {
        for (index, segment) in holder.segments.iter().enumerate() {
            for (field, dimension) in [
                ("lower_diameter", segment.lower_diameter),
                ("upper_diameter", segment.upper_diameter),
                ("height", segment.height),
            ] {
                positive(dimension, &format!("holder.segments[{index}].{field}"))?;
            }
        }
        let envelope = holder.envelope();
        for (index, &[(_, lower_radius), (local_top, upper_radius)]) in
            envelope.as_chunks::<2>().0.iter().enumerate()
        {
            let z = stickout + local_top;
            if !z.is_finite() || z <= self.at.z {
                return Err(invalid(
                    &format!("holder.segments[{index}].height"),
                    "The holder segment cannot advance the axial height.",
                ));
            }
            self.join(ComponentKind::Holder, lower_radius);
            self.line(ComponentKind::Holder, ProfilePoint::new(upper_radius, z));
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(Profile, Vec<Component>), CutterError> {
        if let Some((kind, _)) = self.segments.last().copied() {
            self.join(kind, 0.0);
        }
        let profile = Profile::new(self.segments.iter().map(|(_, segment)| *segment).collect())?;
        let mut components: Vec<Component> = Vec::new();
        for ((kind, _), segment) in self.segments.into_iter().zip(profile.segments()) {
            let role = segment.role();
            if let Some(component) = components
                .last_mut()
                .filter(|last| last.kind == kind && last.role == role)
            {
                component.segments.push(*segment);
            } else {
                components.push(Component {
                    kind,
                    role,
                    segments: vec![*segment],
                });
            }
        }
        Ok((profile, components))
    }
}

pub(crate) fn invalid(field: &str, message: &str) -> CutterError {
    CutterError::InvalidDimension {
        field: field.to_owned(),
        message: message.to_owned(),
    }
}

pub(crate) fn positive(value: f64, field: &str) -> Result<f64, CutterError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(invalid(
            field,
            "Enter a finite dimension greater than zero.",
        ));
    }
    Ok(value)
}

fn height_above(base: f64, length: f64, field: &str) -> Result<f64, CutterError> {
    let top = base + length;
    if !top.is_finite() || top <= base {
        return Err(invalid(
            field,
            "The length cannot advance the axial height.",
        ));
    }
    Ok(top)
}
