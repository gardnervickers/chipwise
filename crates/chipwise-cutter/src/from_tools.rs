use std::f64::consts::{FRAC_PI_2, PI};

use chipwise_tools::{BarrelKind, Geometry, Holder, HolderRef, Library, Tool, ToolKind};
use serde::{Deserialize, Serialize};

use crate::assembly::{invalid, positive};
use crate::{
    Assembly, AssemblyGeometry, AxialCylinder, BarrelForm, Cutter, CutterError, CutterShape,
    Profile, ProfileSegment, SegmentRole,
};

/// An assumption or a modeling limitation encountered during catalog conversion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappingNote {
    /// Qualified field to review in the catalog entry.
    pub field: String,
    /// Machinist-readable details of the choice made by the mapper.
    pub message: String,
}

/// A mapped cutter with its catalog-conversion notes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MappedCutter {
    /// Resulting cutting-tool model.
    pub cutter: Cutter,
    /// Notes in conversion order.
    pub notes: Vec<MappingNote>,
}

/// A mapped assembly with cutter and assembly conversion notes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MappedAssembly {
    /// Resulting tool and holder geometry.
    pub assembly: Assembly,
    /// Notes in conversion order.
    pub notes: Vec<MappingNote>,
}

impl Cutter {
    /// Maps the metric `chipwise-tools` catalog entry into a revolved cutter.
    ///
    /// Included tip angles and taper half angles enter in degrees and are
    /// converted to radians. Tapered end mills use the catalog's nominal
    /// maximum cutting diameter at the flute end. Dovetail height and slot
    /// width come from the catalog flute length. A skim, tooth, insert, or
    /// thread form that the catalog cannot specify uses an envelope and a
    /// mapping note. A tapered bullnose needs a profile the catalog adapter
    /// cannot build. Other envelopes report any positive taper they omit.
    /// Probe envelopes have no cutting surfaces.
    pub fn from_tool(tool: &Tool) -> Result<MappedCutter, CutterError> {
        let geometry = &tool.geometry;
        let diameter = if tool.kind == ToolKind::BarrelEndmill {
            geometry
                .barrel_diameters()
                .map_err(|err| invalid(err.field, err.message))?
                .maximum
        } else {
            required_positive(geometry.diameter, "geometry.diameter")?
        };
        let mut notes = Vec::new();
        report_unused_taper(tool, &mut notes)?;
        let flute_length = if tool.kind == ToolKind::Probe {
            0.0
        } else {
            required_positive(geometry.flute_length, "geometry.flute_length")?
        };
        let shape = match tool.kind {
            ToolKind::FlatEndmill | ToolKind::SingleFluteEndmill => {
                let taper = taper(geometry.taper_angle)?;
                if taper > 0.0 {
                    let tip_diameter = diameter - 2.0 * flute_length * taper.tan();
                    if !tip_diameter.is_finite() || tip_diameter < 0.0 {
                        return Err(invalid(
                            "geometry.taper_angle",
                            "The taper and flute length give a negative tip diameter. Check the taper, diameter, and flute length.",
                        ));
                    }
                    if let Some(tip) = geometry.tip_diameter
                        && (!tip.is_finite() || (tip - tip_diameter).abs() > 1e-9)
                    {
                        return Err(invalid(
                            "geometry.tip_diameter",
                            "The tip diameter does not agree with the nominal diameter, flute length, and taper.",
                        ));
                    }
                    note(
                        &mut notes,
                        "geometry.diameter",
                        "Derived the tip diameter from the maximum diameter at the flute end, taper, and flute length.",
                    );
                    CutterShape::TaperedFlat {
                        tip_diameter,
                        half_angle: taper,
                        length: flute_length,
                    }
                } else {
                    CutterShape::Flat { diameter }
                }
            }
            ToolKind::BallEndmill => {
                let taper = taper(geometry.taper_angle)?;
                if taper > 0.0 {
                    let radial_run = diameter / 2.0 - flute_length * taper.tan();
                    // Extend the tangent cone to z=0. There its radius is R*cos(a)/(1+sin(a)).
                    let ball_diameter = 2.0 * radial_run * (1.0 + taper.sin()) / taper.cos();
                    if !ball_diameter.is_finite() || ball_diameter <= 0.0 {
                        return Err(invalid(
                            "geometry.taper_angle",
                            "The taper is too steep for the nominal diameter and flute length.",
                        ));
                    }
                    let tangency = (ball_diameter / 2.0) * (1.0 - taper.sin());
                    if flute_length < tangency {
                        return Err(invalid(
                            "geometry.flute_length",
                            "The flute ends before the ball can meet the taper. Check the cutter drawing.",
                        ));
                    }
                    note(
                        &mut notes,
                        "geometry.diameter",
                        "Derived the ball nose diameter from the maximum flute diameter, taper, and flute length.",
                    );
                    CutterShape::TaperedBall {
                        ball_diameter,
                        half_angle: taper,
                        length: flute_length,
                    }
                } else {
                    CutterShape::Ball { diameter }
                }
            }
            ToolKind::BullnoseEndmill => CutterShape::Bull {
                diameter,
                corner_radius: required(geometry.corner_radius, "geometry.corner_radius")?,
            },
            ToolKind::BarrelEndmill => barrel_shape(geometry, diameter)?,
            ToolKind::Drill | ToolKind::SpotDrill => {
                let def = if tool.kind == ToolKind::Drill {
                    118.0
                } else {
                    90.0
                };
                let angle = drill_angle(geometry.tip_angle, def, &mut notes)?;
                let tip_diameter = tip_diameter(geometry, diameter, &mut notes, false)?;
                if angle < PI && (tool.kind == ToolKind::SpotDrill || tip_diameter > 0.0) {
                    CutterShape::Chamfer {
                        diameter,
                        tip_diameter,
                        half_angle: angle / 2.0,
                    }
                } else {
                    CutterShape::Drill {
                        diameter,
                        point_angle: angle,
                    }
                }
            }
            ToolKind::ChamferMill | ToolKind::Countersink | ToolKind::Engraver => {
                CutterShape::Chamfer {
                    diameter,
                    tip_diameter: tip_diameter(geometry, diameter, &mut notes, true)?,
                    half_angle: chamfer_angle(geometry)?,
                }
            }
            ToolKind::Lollipop => CutterShape::Lollipop {
                diameter,
                neck_diameter: required_positive(geometry.neck_diameter, "geometry.neck_diameter")?,
            },
            ToolKind::Dovetail => {
                let neck_diameter =
                    required_positive(geometry.neck_diameter, "geometry.neck_diameter")?;
                let half_angle = match (geometry.taper_angle, geometry.tip_angle) {
                    (Some(angle), _) => half_degrees(angle, "geometry.taper_angle")?,
                    (None, Some(angle)) => {
                        included_degrees(angle, false, "geometry.tip_angle")? / 2.0
                    }
                    (None, None) => {
                        note(
                            &mut notes,
                            "geometry.taper_angle",
                            "Derived the dovetail half angle from its diameters and axial flute length.",
                        );
                        ((diameter - neck_diameter) / 2.0).atan2(flute_length)
                    }
                };
                CutterShape::Dovetail {
                    diameter,
                    neck_diameter,
                    half_angle,
                    height: flute_length,
                }
            }
            ToolKind::SlotMill => CutterShape::TSlot {
                diameter,
                width: flute_length,
                neck_diameter: required_positive(geometry.neck_diameter, "geometry.neck_diameter")?,
            },
            ToolKind::ThreadMill => {
                note(
                    &mut notes,
                    "kind",
                    "Thread mill modeled by its cylindrical cutting head. Thread form and individual teeth are omitted.",
                );
                // The upper edge of a thread mill head also cuts. A flat
                // cylinder would assign the exposed step back to the neck
                // to the non-cutting profile and collide on the first orbit.
                match geometry.neck_diameter {
                    Some(neck_diameter) if neck_diameter < diameter => CutterShape::TSlot {
                        diameter,
                        width: flute_length,
                        neck_diameter,
                    },
                    _ => CutterShape::Flat { diameter },
                }
            }
            ToolKind::FaceMill => {
                // Both stock and load integration must see the same insert
                // envelope. Angles describe the cone, never the helix.
                let corner = geometry.corner_radius.unwrap_or_default();
                if geometry.tip_angle.is_some() || geometry.taper_angle.is_some_and(|a| a > 0.) {
                    if corner != 0. || geometry.tip_diameter.is_none() {
                        // Imported insert catalogs can carry relief angles and
                        // corner radii without enough data for a cutting cone.
                        note(
                            &mut notes,
                            "geometry.tip_diameter",
                            "Face mill envelope omits the incompletely specified insert profile.",
                        );
                        CutterShape::Flat { diameter }
                    } else {
                        CutterShape::Chamfer {
                            diameter,
                            tip_diameter: tip_diameter(geometry, diameter, &mut notes, false)?,
                            half_angle: chamfer_angle(geometry)?,
                        }
                    }
                } else if geometry.tip_diameter.is_some_and(|d| d != diameter) {
                    return Err(invalid(
                        "geometry.tip_angle",
                        "A reduced face mill tip needs a cone angle.",
                    ));
                } else if corner != 0. {
                    CutterShape::Bull {
                        diameter,
                        corner_radius: corner,
                    }
                } else {
                    CutterShape::Flat { diameter }
                }
            }
            ToolKind::Counterbore => CutterShape::Flat { diameter },
            ToolKind::Reamer | ToolKind::Tap | ToolKind::BoringBar | ToolKind::Other => {
                let message = match tool.kind {
                    ToolKind::Reamer => {
                        "Reamer modeled by its cylindrical envelope. Lead and flute relief are omitted."
                    }
                    ToolKind::Tap => {
                        "Tap modeled by its outer cylindrical envelope. Thread form and lead are omitted."
                    }
                    ToolKind::BoringBar => {
                        "Boring bar modeled by its revolved envelope. Insert shape and radial asymmetry are omitted."
                    }
                    _ => {
                        "Unrecognized tool modeled by a flat-ended cylinder at the catalog diameter."
                    }
                };
                note(&mut notes, "kind", message);
                CutterShape::Flat { diameter }
            }
            ToolKind::Probe => {
                let mut segments = CutterShape::Ball { diameter }
                    .profile(diameter)
                    .map_err(geometry_error)?
                    .segments()
                    .to_vec();
                for segment in &mut segments {
                    match segment {
                        ProfileSegment::Line { role, .. } | ProfileSegment::Arc { role, .. } => {
                            *role = SegmentRole::NonCutting;
                        }
                    }
                }
                note(
                    &mut notes,
                    "kind",
                    "Modeled the probe with a rounded, non-cutting stylus envelope one diameter long.",
                );
                CutterShape::Generic(Profile::new(segments)?)
            }
        };
        let mut cutter = Cutter::new(shape, flute_length).map_err(geometry_error)?;
        if let Some(barrel) = geometry
            .barrel
            .filter(|_| tool.kind == ToolKind::BarrelEndmill)
        {
            cutter = cutter.with_barrel_contact_zone(barrel.contact_zone_length)?;
        }
        Ok(MappedCutter { cutter, notes })
    }
}

fn barrel_shape(geometry: &Geometry, diameter: f64) -> Result<CutterShape, CutterError> {
    let barrel = geometry.barrel.ok_or_else(|| missing("geometry.barrel"))?;
    let profile_radius = barrel.profile_radius;
    let corner_radius = geometry.corner_radius.unwrap_or(0.0);
    let form = match barrel.form {
        BarrelKind::Tangent => BarrelForm::Tangent {
            diameter,
            profile_radius,
            corner_radius,
            crown_height: required(barrel.crown_height, "geometry.barrel.crown_height")?,
        },
        BarrelKind::Taper => BarrelForm::Taper {
            tip_diameter: required(geometry.tip_diameter, "geometry.tip_diameter")?,
            profile_radius,
            corner_radius,
            half_angle: required(geometry.taper_angle, "geometry.taper_angle")?.to_radians(),
        },
        BarrelKind::Lens => BarrelForm::Lens {
            diameter,
            profile_radius,
            corner_radius,
        },
    };
    Ok(CutterShape::Barrel { form })
}

impl Assembly {
    /// Maps a cutter and holder, resolving inline holders when no override is supplied.
    ///
    /// A missing stickout is estimated from the recorded gauge dimensions or
    /// the modeled cutter and neck length. Use mapping notes and [`Self::check`]
    /// to identify assumptions before relying on reach and clearance.
    pub fn from_tool(tool: &Tool, holder: Option<&Holder>) -> Result<MappedAssembly, CutterError> {
        Self::from_tool_with_spindle(tool, holder, None)
    }

    /// Map a catalog assembly and include the machine's spindle-nose envelope.
    pub fn from_tool_with_spindle(
        tool: &Tool,
        holder: Option<&Holder>,
        spindle_nose: Option<AxialCylinder>,
    ) -> Result<MappedAssembly, CutterError> {
        let holder = holder.or_else(|| tool.inline_holder());
        if holder.is_none()
            && let Some(HolderRef::Id(id)) = &tool.holder
        {
            return Err(CutterError::UnresolvedHolder { id: id.clone() });
        }
        let MappedCutter { cutter, mut notes } = Cutter::from_tool(tool)?;
        let neck = tool_neck(tool)?;
        let shank_diameter = if let Some(diameter) = tool.geometry.shank_diameter {
            positive(diameter, "geometry.shank_diameter")?
        } else {
            note(
                &mut notes,
                "geometry.shank_diameter",
                "Used the nominal cutter diameter for the unmeasured shank.",
            );
            if tool.kind == ToolKind::BarrelEndmill {
                2.0 * cutter.profile().max_radius()
            } else {
                required_positive(tool.geometry.diameter, "geometry.diameter")?
            }
        };
        let stickout = match tool.stickout {
            Some(length) => {
                if tool.stickout_is_estimate {
                    note(
                        &mut notes,
                        "stickout",
                        "The catalog recorded stickout as an estimate.",
                    );
                }
                positive(length, "stickout")?
            }
            None => {
                let from_gauge = tool
                    .gauge_length
                    .zip(holder.and_then(|holder| holder.gauge_length))
                    .filter(|(assembly, holder)| {
                        assembly.is_finite()
                            && holder.is_finite()
                            && *holder > 0.0
                            && assembly > holder
                    })
                    .map(|(assembly, holder)| assembly - holder);
                if let Some(length) = from_gauge {
                    note(
                        &mut notes,
                        "stickout",
                        "Estimated stickout from the difference between assembly and holder gauge lengths.",
                    );
                    length
                } else {
                    note(
                        &mut notes,
                        "stickout",
                        "Estimated minimum stickout from the cutter and neck lengths without exposed shank.",
                    );
                    cutter.profile().z_range().1 + neck.map_or(0.0, |neck| neck.length)
                }
            }
        };
        let gauge_length = tool.assembly_gauge_length(holder);
        if gauge_length.is_none() {
            note(
                &mut notes,
                "gauge_length",
                if holder.and_then(|holder| holder.gauge_length).is_some() {
                    "Estimated the gauge line from stickout and the holder gauge length."
                } else {
                    "Estimated the gauge line at the end of the modeled tool and holder stack."
                },
            );
        }
        if holder.is_none() {
            note(
                &mut notes,
                "holder",
                "No holder envelope is available for assembly clearance.",
            );
        }
        let geometry = AssemblyGeometry {
            stickout,
            shank_diameter,
            neck,
            gauge_length,
            spindle_nose,
        };
        Ok(MappedAssembly {
            assembly: Self::new(cutter, geometry, holder)?,
            notes,
        })
    }

    /// Maps a library tool using [`Library::holder_for`] to resolve its holder reference.
    pub fn from_library_tool(
        library: &Library,
        tool: &Tool,
    ) -> Result<MappedAssembly, CutterError> {
        Self::from_tool(tool, library.holder_for(tool))
    }
}

fn report_unused_taper(tool: &Tool, notes: &mut Vec<MappingNote>) -> Result<(), CutterError> {
    let geometry = &tool.geometry;
    let Some(angle) = geometry.taper_angle.filter(|&angle| angle > 0.0) else {
        return Ok(());
    };
    let message = match tool.kind {
        ToolKind::BullnoseEndmill => {
            return Err(invalid(
                "geometry.taper_angle",
                "The bullnose profile cannot represent a tapered cutting flank. Supply a measured profile for this cutter.",
            ));
        }
        ToolKind::FlatEndmill
        | ToolKind::SingleFluteEndmill
        | ToolKind::BallEndmill
        | ToolKind::BarrelEndmill
        | ToolKind::Dovetail => return Ok(()),
        ToolKind::FaceMill
            if geometry.corner_radius.unwrap_or_default() != 0.
                || geometry.tip_diameter.is_none() =>
        {
            "The face mill envelope omits the recorded taper angle."
        }
        ToolKind::FaceMill | ToolKind::ChamferMill | ToolKind::Countersink | ToolKind::Engraver => {
            if geometry
                .tip_angle
                .is_some_and(|tip| (tip / 2.0 - angle).abs() > 1e-9)
            {
                "Used the explicit included tip angle in place of the conflicting taper half-angle."
            } else {
                return Ok(());
            }
        }
        _ => "The mapped envelope omits the recorded taper angle.",
    };
    note(notes, "geometry.taper_angle", message);
    Ok(())
}

fn tool_neck(tool: &Tool) -> Result<Option<AxialCylinder>, CutterError> {
    let geometry = &tool.geometry;
    match (geometry.neck_diameter, geometry.neck_length) {
        (Some(diameter), Some(length)) => Ok(Some(AxialCylinder {
            diameter: positive(diameter, "geometry.neck_diameter")?,
            length: positive(length, "geometry.neck_length")?,
        })),
        (None, None) => Ok(None),
        (Some(_), None)
            if matches!(
                tool.kind,
                ToolKind::Lollipop | ToolKind::Dovetail | ToolKind::SlotMill
            ) =>
        {
            Ok(None)
        }
        (Some(_), None) => Err(missing("geometry.neck_length")),
        (None, Some(_)) => Err(missing("geometry.neck_diameter")),
    }
}

fn tip_diameter(
    geometry: &Geometry,
    diameter: f64,
    notes: &mut Vec<MappingNote>,
    warn: bool,
) -> Result<f64, CutterError> {
    if let Some(tip) = geometry.tip_diameter {
        if !tip.is_finite() || tip < 0.0 || tip > diameter {
            return Err(invalid(
                "geometry.tip_diameter",
                "Enter a tip diameter between zero and the maximum cutting diameter.",
            ));
        }
        Ok(tip)
    } else {
        if warn {
            note(
                notes,
                "geometry.tip_diameter",
                "Used a pointed tip because no tip diameter was recorded.",
            );
        }
        Ok(0.0)
    }
}

fn chamfer_angle(geometry: &Geometry) -> Result<f64, CutterError> {
    if let Some(included) = geometry.tip_angle {
        Ok(included_degrees(included, false, "geometry.tip_angle")? / 2.0)
    } else {
        half_degrees(
            required(geometry.taper_angle, "geometry.tip_angle")?,
            "geometry.taper_angle",
        )
    }
}

fn drill_angle(
    angle: Option<f64>,
    default: f64,
    notes: &mut Vec<MappingNote>,
) -> Result<f64, CutterError> {
    let included = angle.unwrap_or_else(|| {
        note(
            notes,
            "geometry.tip_angle",
            &format!("Used a {default} degree included point angle because none was recorded."),
        );
        default
    });
    included_degrees(included, true, "geometry.tip_angle")
}

fn included_degrees(angle: f64, permit_flat: bool, field: &str) -> Result<f64, CutterError> {
    if !angle.is_finite() || angle <= 0.0 || angle > 180.0 || (!permit_flat && angle == 180.0) {
        return Err(invalid(
            field,
            "Enter a positive included angle below 180 degrees, or 180 degrees for a flat drill point.",
        ));
    }
    Ok(angle.to_radians())
}

fn taper(angle: Option<f64>) -> Result<f64, CutterError> {
    let angle = angle.unwrap_or(0.0);
    if angle == 0.0 {
        return Ok(0.0);
    }
    half_degrees(angle, "geometry.taper_angle")
}

fn half_degrees(angle: f64, field: &str) -> Result<f64, CutterError> {
    let radians = angle.to_radians();
    if !radians.is_finite() || radians <= 0.0 || radians >= FRAC_PI_2 {
        return Err(invalid(
            field,
            "Enter an angle to the tool axis between zero and 90 degrees.",
        ));
    }
    Ok(radians)
}

fn geometry_error(error: CutterError) -> CutterError {
    match error {
        CutterError::InvalidDimension { field, message } => {
            let field = match field.as_str() {
                "ball_diameter" => "diameter",
                "height" | "width" | "length" => "flute_length",
                "point_angle" => "tip_angle",
                "half_angle" => "taper_angle",
                "profile_radius" => "barrel.profile_radius",
                "crown_height" => "barrel.crown_height",
                other => other,
            };
            invalid(&format!("geometry.{field}"), &message)
        }
        other => other,
    }
}

fn note(notes: &mut Vec<MappingNote>, field: &str, message: &str) {
    notes.push(MappingNote {
        field: field.to_owned(),
        message: message.to_owned(),
    });
}

fn missing(field: &str) -> CutterError {
    CutterError::MissingDimension {
        field: field.to_owned(),
    }
}

fn required(value: Option<f64>, field: &str) -> Result<f64, CutterError> {
    value.ok_or_else(|| missing(field))
}

fn required_positive(value: Option<f64>, field: &str) -> Result<f64, CutterError> {
    positive(required(value, field)?, field)
}
