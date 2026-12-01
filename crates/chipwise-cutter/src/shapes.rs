use std::f64::consts::{FRAC_PI_2, PI};

use serde::{Deserialize, Serialize};

use crate::{CutterError, Profile, ProfilePoint, ProfileSegment, SegmentRole};

/// A circle-segment cutter form. Lengths are in millimetres and angles in radians.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BarrelForm {
    /// A convex flank with its maximum radius at an axial tangent (the crown).
    ///
    /// A circular corner blends the bottom disc into the flank. The flank
    /// continues to the flute length, which may extend above the crown.
    Tangent {
        /// Maximum cutting diameter, at the crown.
        diameter: f64,
        /// Radius of the circular flank.
        profile_radius: f64,
        /// Bottom blend radius, or zero for a sharp intersection.
        corner_radius: f64,
        /// Height of the widest point above the programmed tip.
        crown_height: f64,
    },
    /// A convex flank tangent to a virtual cone at the top of the flutes.
    ///
    /// The cone flares toward the spindle. A circular corner blends the
    /// bottom disc into the flank. The virtual cone specifies the top tangent.
    Taper {
        /// Diameter of the flat face at the programmed tip.
        tip_diameter: f64,
        /// Radius of the circular flank.
        profile_radius: f64,
        /// Bottom blend radius, or zero for a sharp intersection.
        corner_radius: f64,
        /// Angle between the virtual cone flank and the spindle axis.
        half_angle: f64,
    },
    /// A shallow spherical end face blended into a cylindrical flank.
    Lens {
        /// Diameter of the cylindrical flank.
        diameter: f64,
        /// Radius of the spherical end face, at least half the diameter.
        profile_radius: f64,
        /// Radius of the blend to the cylindrical flank, or zero for a sharp rim.
        corner_radius: f64,
    },
}

/// A named cutter envelope or a user-supplied profile.
///
/// All dimensions are in millimetres and all angles in radians. The shape
/// identifies an analytic contact form. Its built profile gives the actual
/// geometry and roles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "geometry", rename_all = "snake_case")]
pub enum CutterShape {
    /// A flat-ended cylinder.
    Flat {
        /// Cutter diameter.
        diameter: f64,
    },
    /// A hemispherical nose followed by a cylindrical flank.
    Ball {
        /// Diameter of the ball and flank.
        diameter: f64,
    },
    /// A flat face blended into a cylindrical flank by a toroidal corner.
    Bull {
        /// Cutter diameter.
        diameter: f64,
        /// Corner radius, from zero through half the diameter.
        corner_radius: f64,
    },
    /// A conical point followed by a cylindrical flank.
    Drill {
        /// Cutter diameter.
        diameter: f64,
        /// Full included point angle. A flat point has angle π.
        point_angle: f64,
    },
    /// A blunt or sharp conical tip followed by a cylindrical flank.
    Chamfer {
        /// Diameter above the cone.
        diameter: f64,
        /// Diameter at the programmed tip, including zero for a sharp tip.
        tip_diameter: f64,
        /// Angle between the cone flank and the spindle axis.
        half_angle: f64,
    },
    /// A widening conical flank starting at a flat or pointed tip.
    TaperedFlat {
        /// Diameter at the programmed tip, including zero for a sharp tip.
        tip_diameter: f64,
        /// Angle between the cone flank and the spindle axis.
        half_angle: f64,
        /// Axial extent of the cone, including any non-cutting tail.
        length: f64,
    },
    /// A spherical nose tangent to a widening conical flank.
    TaperedBall {
        /// Diameter of the sphere used to form the nose.
        ball_diameter: f64,
        /// Angle between the cone flank and the spindle axis.
        half_angle: f64,
        /// Axial extent from the programmed tip, including any non-cutting tail.
        length: f64,
    },
    /// A spherical head that narrows to a smaller cylindrical neck.
    Lollipop {
        /// Maximum diameter of the head.
        diameter: f64,
        /// Diameter where the upper hemisphere meets the neck.
        neck_diameter: f64,
    },
    /// A circle-segment cutter.
    Barrel {
        /// The geometric form of the cutter.
        form: BarrelForm,
    },
    /// A flat-ended head narrowing toward the spindle.
    Dovetail {
        /// Maximum diameter at the tip.
        diameter: f64,
        /// Diameter at the top of the head.
        neck_diameter: f64,
        /// Angle between the cone flank and the spindle axis.
        half_angle: f64,
        /// Axial extent of the tapered head, consistent with both diameters and the angle.
        height: f64,
    },
    /// A cylindrical slotting head with a radial step back to the neck.
    TSlot {
        /// Diameter of the head.
        diameter: f64,
        /// Axial width of the head.
        width: f64,
        /// Diameter on the spindle side of the upper shoulder.
        neck_diameter: f64,
    },
    /// A user-supplied profile in the programmed-tip frame, with explicit roles.
    Generic(Profile),
}

impl CutterShape {
    /// Build and validate the envelope for an axial flute length.
    ///
    /// Ordinary shapes end at the supplied flute length. A length shorter
    /// than the specified corner, point, or undercut head is an error.
    /// The undercut shapes can include a non-cutting neck up to this length.
    /// Tapered shapes use their explicit length and preserve any material
    /// above the flute as non-cutting. A generic envelope retains its geometry
    /// and roles. Its flute length must bound all cutting segments and may be
    /// zero for a wholly non-cutting shape.
    pub fn profile(&self, flute_length: f64) -> Result<Profile, CutterError> {
        if let Self::Generic(profile) = self {
            nonnegative(flute_length, "flute_length")?;
            let (bottom, top) = profile.z_range();
            if bottom != 0.0 {
                return Err(invalid(
                    "profile",
                    "The cutter profile must start at the programmed tip (z = 0).",
                ));
            }
            if flute_length > top
                || profile
                    .cutting_z_range()
                    .is_some_and(|(_, z)| z > flute_length)
            {
                return Err(invalid(
                    "flute_length",
                    "The flute length must cover the cutting segments and fit within the profile.",
                ));
            }
            return Ok(profile.clone());
        }

        positive(flute_length, "flute_length")?;
        let mut outline = Outline::new();
        match *self {
            Self::Flat { diameter } => {
                let r = positive(diameter, "diameter")? / 2.0;
                outline.cut_line(r, 0.0);
                outline.cut_line(r, flute_length);
            }
            Self::Ball { diameter } => {
                let r = positive(diameter, "diameter")? / 2.0;
                require_flute(flute_length, r)?;
                outline.cut_arc(r, r, 0.0, r);
                outline.cut_line(r, flute_length);
            }
            Self::Bull {
                diameter,
                corner_radius,
            } => {
                let r = positive(diameter, "diameter")? / 2.0;
                let c = bounded_radius(corner_radius, r)?;
                require_flute(flute_length, c)?;
                outline.cut_line(r - c, 0.0);
                outline.cut_arc(r, c, r - c, c);
                outline.cut_line(r, flute_length);
            }
            Self::Drill {
                diameter,
                point_angle,
            } => {
                let r = positive(diameter, "diameter")? / 2.0;
                if !point_angle.is_finite() || point_angle <= 0.0 || point_angle > PI {
                    return Err(invalid(
                        "point_angle",
                        "Enter an included angle greater than zero and at most π radians.",
                    ));
                }
                let shoulder = if point_angle == PI {
                    0.0
                } else {
                    r / (point_angle / 2.0).tan()
                };
                let shoulder = fitted_length(flute_length, shoulder, "flute_length")?;
                outline.cut_line(r, shoulder);
                outline.cut_line(r, flute_length);
            }
            Self::Chamfer {
                diameter,
                tip_diameter,
                half_angle,
            } => {
                let r = positive(diameter, "diameter")? / 2.0;
                let tip_r = nonnegative(tip_diameter, "tip_diameter")? / 2.0;
                if tip_r > r {
                    return Err(invalid(
                        "tip_diameter",
                        "The tip diameter cannot exceed the cutter diameter.",
                    ));
                }
                let slope = strict_half_angle(half_angle)?.tan();
                let shoulder = (r - tip_r) / slope;
                let shoulder = fitted_length(flute_length, shoulder, "flute_length")?;
                outline.cut_line(tip_r, 0.0);
                outline.cut_line(r, shoulder);
                outline.cut_line(r, flute_length);
            }
            Self::TaperedFlat {
                tip_diameter,
                half_angle,
                length,
            } => {
                tapered_length(flute_length, length, 0.0)?;
                let tip_r = nonnegative(tip_diameter, "tip_diameter")? / 2.0;
                let slope = taper_half_angle(half_angle)?.tan();
                if tip_r == 0.0 && slope == 0.0 {
                    return Err(invalid(
                        "tip_diameter",
                        "A zero-angle taper needs a positive tip diameter.",
                    ));
                }
                outline.cut_line(tip_r, 0.0);
                outline.cut_line(tip_r + slope * flute_length, flute_length);
                outline.line(tip_r + slope * length, length, SegmentRole::NonCutting);
            }
            Self::TaperedBall {
                ball_diameter,
                half_angle,
                length,
            } => {
                let r = positive(ball_diameter, "ball_diameter")? / 2.0;
                let angle = taper_half_angle(half_angle)?;
                let (sine, cosine) = angle.sin_cos();
                // Near a steep taper, cosine² / (1 + sine) keeps the nose height.
                let z_tangent = r * cosine * cosine / (1.0 + sine);
                let r_tangent = r * cosine;
                let z_tangent = tapered_length(flute_length, length, z_tangent)?;
                let nose = ProfilePoint::new(0.0, r);
                if flute_length < z_tangent {
                    outline.arc(
                        flute_length.sqrt() * (2.0 * r - flute_length).sqrt(),
                        flute_length,
                        nose,
                        SegmentRole::Cutting,
                    );
                    outline.arc(r_tangent, z_tangent, nose, SegmentRole::NonCutting);
                } else {
                    outline.arc(r_tangent, z_tangent, nose, SegmentRole::Cutting);
                    outline.cut_line(
                        r_tangent + (flute_length - z_tangent) * angle.tan(),
                        flute_length,
                    );
                }
                outline.line(
                    r_tangent + (length - z_tangent) * angle.tan(),
                    length,
                    SegmentRole::NonCutting,
                );
            }
            Self::Lollipop {
                diameter,
                neck_diameter,
            } => {
                let r = positive(diameter, "diameter")? / 2.0;
                let neck = smaller_neck(neck_diameter, diameter)?;
                let head = fitted_length(flute_length, r + chord(r, neck), "flute_length")?;
                outline.cut_arc(neck, head, 0.0, r);
                outline.line(neck, flute_length, SegmentRole::NonCutting);
            }
            Self::Barrel { ref form } => form.outline(&mut outline, flute_length)?,
            Self::Dovetail {
                diameter,
                neck_diameter,
                half_angle,
                height,
            } => {
                let r = positive(diameter, "diameter")? / 2.0;
                let neck = smaller_neck(neck_diameter, diameter)?;
                let height = positive(height, "height")?;
                let radial_change = height * strict_half_angle(half_angle)?.tan();
                if (radial_change - (r - neck)).abs() > 1e-9 {
                    return Err(invalid(
                        "height",
                        "The head height, diameters and taper angle do not describe the same dovetail.",
                    ));
                }
                require_flute(flute_length, height)?;
                outline.cut_line(r, 0.0);
                outline.cut_line(neck, height);
                outline.line(neck, flute_length, SegmentRole::NonCutting);
            }
            Self::TSlot {
                diameter,
                width,
                neck_diameter,
            } => {
                let r = positive(diameter, "diameter")? / 2.0;
                let neck = smaller_neck(neck_diameter, diameter)?;
                let width = positive(width, "width")?;
                require_flute(flute_length, width)?;
                outline.cut_line(r, 0.0);
                outline.cut_line(r, width);
                outline.cut_line(neck, width);
                outline.line(neck, flute_length, SegmentRole::NonCutting);
            }
            // Returned above, where explicit roles and a zero cutting length are handled.
            Self::Generic(ref profile) => return Ok(profile.clone()),
        }

        Profile::new(outline.segments)
    }
}

impl BarrelForm {
    fn outline(&self, outline: &mut Outline, length: f64) -> Result<(), CutterError> {
        match *self {
            Self::Tangent {
                diameter,
                profile_radius,
                corner_radius,
                crown_height,
            } => {
                let r_max = positive(diameter, "diameter")? / 2.0;
                let radius = positive(profile_radius, "profile_radius")?;
                let corner = barrel_corner(corner_radius, radius)?;
                let crown = nonnegative(crown_height, "crown_height")?;
                if crown > length || crown < corner || crown >= radius {
                    return Err(invalid(
                        "crown_height",
                        "The crown must be in the flute range above the bottom blend and within the flank radius.",
                    ));
                }
                let rise = crown - corner;
                let center_distance = radius - corner;
                if rise >= center_distance {
                    return Err(invalid(
                        "crown_height",
                        "The chosen flank radius and crown height cannot meet the bottom blend.",
                    ));
                }
                // The small center sits a distance R-c from the flank center.
                let blend_cosine = chord(center_distance, rise) / center_distance;
                let blend_sine = rise / center_distance;
                let face_radius = r_max
                    - (corner + sagitta_with_ratio(center_distance, blend_sine, blend_cosine));
                if face_radius < 0.0 {
                    return Err(invalid(
                        "diameter",
                        "The cutting diameter is too small for the bottom blend and crown.",
                    ));
                }
                let join = ProfilePoint::new(
                    face_radius + corner * blend_cosine,
                    corner * (1.0 - blend_sine),
                );
                let center = ProfilePoint::new(r_max - radius, crown);
                let top_r = r_max - circle_sagitta(radius, length - crown);
                if !top_r.is_finite() || top_r < 0.0 || length - crown > radius {
                    return Err(invalid(
                        "flute_length",
                        "The flute ends beyond the usable flank of the barrel.",
                    ));
                }
                outline.cut_line(face_radius, 0.0);
                outline.cut_arc(join.r, join.z, face_radius, corner);
                outline.arc(top_r, length, center, SegmentRole::Cutting);
            }
            Self::Taper {
                tip_diameter,
                profile_radius,
                corner_radius,
                half_angle,
            } => {
                let face_r = nonnegative(tip_diameter, "tip_diameter")? / 2.0;
                let radius = positive(profile_radius, "profile_radius")?;
                let corner = barrel_corner(corner_radius, radius)?;
                let angle = strict_half_angle(half_angle)?;
                let (sine, cosine) = angle.sin_cos();
                let rise = length + radius * sine - corner;
                let center_distance = radius - corner;
                if rise >= center_distance || rise <= center_distance * sine {
                    return Err(invalid(
                        "flute_length",
                        "The flute length must fit between the bottom blend and the tangent on the tapered barrel.",
                    ));
                }
                let join_cosine = chord(center_distance, rise) / center_distance;
                let join_sine = rise / center_distance;
                let join =
                    ProfilePoint::new(face_r + corner * join_cosine, corner * (1.0 - join_sine));
                let center = ProfilePoint::new(
                    face_r - center_distance * join_cosine,
                    length + radius * sine,
                );
                // Difference of two nearby cosines without subtracting large radii.
                let top_r = face_r
                    + corner * join_cosine
                    + radius * (join_sine - sine) * (join_sine + sine) / (cosine + join_cosine);
                outline.cut_line(face_r, 0.0);
                outline.cut_arc(join.r, join.z, face_r, corner);
                outline.arc(top_r, length, center, SegmentRole::Cutting);
            }
            Self::Lens {
                diameter,
                profile_radius,
                corner_radius,
            } => {
                let radius = positive(diameter, "diameter")? / 2.0;
                let lens = positive(profile_radius, "profile_radius")?;
                if lens < radius {
                    return Err(invalid(
                        "profile_radius",
                        "The lens radius cannot be smaller than half the cutter diameter.",
                    ));
                }
                let corner = bounded_radius(corner_radius, radius)?;
                if corner == radius {
                    return Err(invalid(
                        "corner_radius",
                        "The lens needs a blend smaller than the cutter radius.",
                    ));
                }
                let blend_r = radius - corner;
                let center_distance = lens - corner;
                let cosine = blend_r / center_distance;
                let sine = chord(center_distance, blend_r) / center_distance;
                let shoulder = fitted_length(
                    length,
                    corner + sagitta_with_ratio(center_distance, cosine, sine),
                    "flute_length",
                )?;
                let join_z = sagitta_with_ratio(lens, cosine, sine).min(shoulder);
                let join_r = lens * cosine;
                outline.cut_arc(join_r, join_z, 0.0, lens);
                outline.cut_arc(radius, shoulder, blend_r, shoulder);
                outline.cut_line(radius, length);
            }
        }
        Ok(())
    }
}

/// A validated cutter and its derived envelope.
///
/// Serialization stores the shape and flute length. Deserialization rebuilds
/// the profile through the same validation as the constructor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "CutterDefinition")]
pub struct Cutter {
    shape: CutterShape,
    flute_length: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    barrel_contact_zone_length: Option<f64>,
    #[serde(skip)]
    profile: Profile,
}

#[derive(Deserialize)]
struct CutterDefinition {
    shape: CutterShape,
    flute_length: f64,
    barrel_contact_zone_length: Option<f64>,
}

impl TryFrom<CutterDefinition> for Cutter {
    type Error = CutterError;

    fn try_from(value: CutterDefinition) -> Result<Self, Self::Error> {
        let cutter = Self::new(value.shape, value.flute_length)?;
        match value.barrel_contact_zone_length {
            Some(length) => cutter.with_barrel_contact_zone(length),
            None => Ok(cutter),
        }
    }
}

impl Cutter {
    /// Build the profile from the named shape and nominal axial flute length.
    pub fn new(shape: CutterShape, flute_length: f64) -> Result<Self, CutterError> {
        let profile = shape.profile(flute_length)?;
        Ok(Self {
            shape,
            flute_length,
            barrel_contact_zone_length: None,
            profile,
        })
    }

    pub(crate) fn with_barrel_contact_zone(mut self, length: f64) -> Result<Self, CutterError> {
        let field = "geometry.barrel.contact_zone_length";
        let Some((_, actual)) = self.barrel_contact_zone() else {
            return Err(invalid(field, "The cutter has no barrel arc."));
        };
        if !length.is_finite() || length <= 0.0 || length > actual + 1e-9 * actual.max(1.0) {
            return Err(invalid(
                field,
                "The contact zone must fit within the main barrel arc.",
            ));
        }
        self.barrel_contact_zone_length = Some(length.min(actual));
        Ok(self)
    }

    /// The barrel's main cutting arc and the usable meridian length centered on it.
    ///
    /// Catalog tools use their specified contact range. A barrel made directly
    /// with [`Self::new`] uses the full arc. Other shapes have no barrel zone.
    pub fn barrel_contact_zone(&self) -> Option<(&ProfileSegment, f64)> {
        let CutterShape::Barrel { form } = &self.shape else {
            return None;
        };
        let segments = self.profile.segments();
        let (segment, radius) = match *form {
            BarrelForm::Tangent { profile_radius, .. }
            | BarrelForm::Taper { profile_radius, .. } => (segments.last()?, profile_radius),
            BarrelForm::Lens { profile_radius, .. } => (segments.first()?, profile_radius),
        };
        let (arc_radius, length) = segment.arc_dimensions()?;
        if (arc_radius - radius).abs() > 16.0 * f64::EPSILON * radius {
            // A limiting form can end at its blend, leaving no main arc.
            return None;
        }
        Some((segment, self.barrel_contact_zone_length.unwrap_or(length)))
    }

    /// The parametric shape for naming and analytic fast-path dispatch.
    pub fn shape(&self) -> &CutterShape {
        &self.shape
    }

    /// The authoritative envelope and cutting roles in the programmed-tip frame.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// The specified axial flute length in millimetres.
    ///
    /// Use the profile's explicit roles to distinguish cutting from non-cutting
    /// surfaces in envelopes with undercuts or custom segments.
    pub fn flute_length(&self) -> f64 {
        self.flute_length
    }
}

struct Outline {
    end: ProfilePoint,
    segments: Vec<ProfileSegment>,
}

impl Outline {
    fn new() -> Self {
        Self {
            end: ProfilePoint::new(0.0, 0.0),
            segments: Vec::new(),
        }
    }

    fn cut_line(&mut self, r: f64, z: f64) {
        self.line(r, z, SegmentRole::Cutting);
    }

    fn cut_arc(&mut self, r: f64, z: f64, center_r: f64, center_z: f64) {
        self.arc(
            r,
            z,
            ProfilePoint::new(center_r, center_z),
            SegmentRole::Cutting,
        );
    }

    fn line(&mut self, r: f64, z: f64, role: SegmentRole) {
        let end = ProfilePoint::new(r, z);
        if end != self.end {
            self.segments.push(ProfileSegment::Line {
                start: self.end,
                end,
                role,
            });
            self.end = end;
        }
    }

    fn arc(&mut self, r: f64, z: f64, center: ProfilePoint, role: SegmentRole) {
        let end = ProfilePoint::new(r, z);
        if end != self.end {
            self.segments.push(ProfileSegment::Arc {
                start: self.end,
                end,
                center,
                ccw: true,
                role,
            });
            self.end = end;
        }
    }
}

fn invalid(field: &str, message: &str) -> CutterError {
    CutterError::InvalidDimension {
        field: field.into(),
        message: message.into(),
    }
}

fn positive(value: f64, field: &str) -> Result<f64, CutterError> {
    if value.is_finite() && value > 0.0 {
        Ok(value)
    } else {
        Err(invalid(
            field,
            "Enter a finite dimension greater than zero.",
        ))
    }
}

fn nonnegative(value: f64, field: &str) -> Result<f64, CutterError> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(invalid(
            field,
            "Enter a finite dimension of zero or greater.",
        ))
    }
}

fn bounded_radius(value: f64, radius: f64) -> Result<f64, CutterError> {
    if value.is_finite() && (0.0..=radius).contains(&value) {
        Ok(value)
    } else {
        Err(invalid(
            "corner_radius",
            "Enter a corner radius from zero through half the diameter.",
        ))
    }
}

fn barrel_corner(value: f64, profile_radius: f64) -> Result<f64, CutterError> {
    let corner = nonnegative(value, "corner_radius")?;
    if corner >= profile_radius {
        return Err(invalid(
            "corner_radius",
            "The bottom blend must be smaller than the barrel flank radius.",
        ));
    }
    Ok(corner)
}

fn smaller_neck(neck: f64, diameter: f64) -> Result<f64, CutterError> {
    let neck = positive(neck, "neck_diameter")?;
    if neck >= diameter {
        return Err(invalid(
            "neck_diameter",
            "The neck must be smaller than the cutting head.",
        ));
    }
    Ok(neck / 2.0)
}

fn strict_half_angle(value: f64) -> Result<f64, CutterError> {
    if value > 0.0 && value < FRAC_PI_2 {
        Ok(value)
    } else {
        Err(invalid(
            "half_angle",
            "Enter a flank angle greater than zero and less than π/2 radians.",
        ))
    }
}

fn taper_half_angle(value: f64) -> Result<f64, CutterError> {
    if value == 0.0 {
        Ok(value)
    } else {
        strict_half_angle(value)
    }
}

fn require_flute(flute_length: f64, head_length: f64) -> Result<(), CutterError> {
    if flute_length >= head_length {
        Ok(())
    } else {
        Err(invalid(
            "flute_length",
            "The flute length is too short to reach the end of the cutting head.",
        ))
    }
}

fn tapered_length(flute_length: f64, length: f64, nose_height: f64) -> Result<f64, CutterError> {
    positive(length, "length")?;
    if flute_length > length {
        return Err(invalid(
            "flute_length",
            "The flute length exceeds the length of the tapered cutter.",
        ));
    }
    fitted_length(length, nose_height, "length")
}

fn fitted_length(limit: f64, geometric: f64, field: &str) -> Result<f64, CutterError> {
    // Accept dimensions that would coincide without trigonometric roundoff.
    if !geometric.is_finite() || geometric - limit > 8.0 * f64::EPSILON * limit {
        return Err(invalid(
            field,
            "The axial length is too short to reach the end of the cutting head.",
        ));
    }
    Ok(geometric.min(limit))
}

fn chord(radius: f64, axial: f64) -> f64 {
    (radius - axial).max(0.0).sqrt() * (radius + axial).sqrt()
}

fn circle_sagitta(radius: f64, axial: f64) -> f64 {
    sagitta_with_ratio(radius, axial / radius, chord(radius, axial) / radius)
}

fn sagitta_with_ratio(radius: f64, sine: f64, cosine: f64) -> f64 {
    radius * sine * sine / (1.0 + cosine)
}
