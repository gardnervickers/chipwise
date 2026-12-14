use std::f64::consts::{FRAC_PI_2, PI};

use chipwise_tools::{
    Geometry, Holder, HolderRef, Library, TAPERED_DIAMETER_TOLERANCE_MM, Tool, ToolKind,
};
use serde::{Deserialize, Serialize};

use crate::assembly::{invalid, positive};
use crate::{
    Assembly, AssemblyGeometry, AxialCylinder, Cutter, CutterError, CutterShape, Profile,
    ProfileSegment, SegmentRole,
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
    /// converted to radians. Tapered end mills use the specified tip diameter,
    /// taper, and flute length. Dovetail height and slot
    /// width come from the catalog flute length. A skim, tooth, insert, or
    /// thread form that the catalog cannot specify uses an envelope and a
    /// mapping note. A tapered bullnose needs a profile the catalog adapter
    /// cannot build. Other envelopes report any positive taper they omit.
    /// Probe envelopes have no cutting surfaces.
    pub fn from_tool(tool: &Tool) -> Result<MappedCutter, CutterError> {
        let geometry = &tool.geometry;
        if tool.kind.is_taperable_endmill() {
            let angle = taper(geometry.taper_angle)?;
            if angle > 0.0 {
                return map_tapered_endmill(tool, angle);
            }
        }
        let diameter = required_positive(geometry.diameter, "geometry.diameter")?;
        let mut notes = Vec::new();
        report_unused_taper(tool, &mut notes)?;
        let flute_length = if tool.kind == ToolKind::Probe {
            0.0
        } else {
            required_positive(geometry.flute_length, "geometry.flute_length")?
        };
        let shape = match tool.kind {
            ToolKind::FlatEndmill | ToolKind::SingleFluteEndmill => CutterShape::Flat { diameter },
            ToolKind::BallEndmill => CutterShape::Ball { diameter },
            ToolKind::BullnoseEndmill => CutterShape::Bull {
                diameter,
                corner_radius: required(geometry.corner_radius, "geometry.corner_radius")?,
            },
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
            ToolKind::FaceMill | ToolKind::Counterbore => CutterShape::Flat { diameter },
            ToolKind::Reamer
            | ToolKind::ThreadMill
            | ToolKind::Tap
            | ToolKind::BoringBar
            | ToolKind::Other => {
                let message = match tool.kind {
                    ToolKind::Reamer => {
                        "Reamer modeled by its cylindrical envelope. Lead and flute relief are omitted."
                    }
                    ToolKind::ThreadMill => {
                        "Thread mill modeled by its cylindrical envelope. Thread form and individual teeth are omitted."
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
        let cutter = Cutter::new(shape, flute_length).map_err(geometry_error)?;
        Ok(MappedCutter { cutter, notes })
    }
}

fn map_tapered_endmill(tool: &Tool, half_angle: f64) -> Result<MappedCutter, CutterError> {
    let geometry = &tool.geometry;
    let tip_diameter = required(geometry.tip_diameter, "geometry.tip_diameter")?;
    let length = required_positive(geometry.flute_length, "geometry.flute_length")?;
    let shape = if tool.kind == ToolKind::BallEndmill {
        CutterShape::TaperedBall {
            ball_diameter: positive(tip_diameter, "geometry.tip_diameter")?,
            half_angle,
            length,
        }
    } else {
        CutterShape::TaperedFlat {
            tip_diameter,
            half_angle,
            length,
        }
    };
    let cutter = Cutter::new(shape, length).map_err(geometry_error)?;
    if let Some(diameter) = geometry.diameter {
        let diameter = positive(diameter, "geometry.diameter")?;
        let expected = tool.max_cutting_diameter().ok_or_else(|| {
            invalid(
                "geometry.flute_length",
                "The tapered cutting diameter is not finite and positive.",
            )
        })?;
        let tolerance = TAPERED_DIAMETER_TOLERANCE_MM;
        if !(expected - tolerance..=expected + tolerance).contains(&diameter) {
            return Err(invalid(
                "geometry.diameter",
                &format!(
                    "geometry.diameter must agree within {tolerance} mm with the {expected:.6} mm flute-end diameter defined by geometry.tip_diameter, geometry.taper_angle, and geometry.flute_length."
                ),
            ));
        }
    }
    Ok(MappedCutter {
        cutter,
        notes: Vec::new(),
    })
}

impl Assembly {
    /// Maps a cutter and holder, resolving inline holders when no override is supplied.
    ///
    /// A missing stickout is estimated from the recorded gauge dimensions or
    /// the modeled cutter and neck length. Use mapping notes and [`Self::check`]
    /// to identify assumptions before relying on reach and clearance.
    pub fn from_tool(tool: &Tool, holder: Option<&Holder>) -> Result<MappedAssembly, CutterError> {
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
            required_positive(tool.max_cutting_diameter(), "geometry.diameter")?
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
            spindle_nose: None,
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
        | ToolKind::Dovetail => return Ok(()),
        ToolKind::ChamferMill | ToolKind::Countersink | ToolKind::Engraver => {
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
                "ball_diameter" => "tip_diameter",
                "height" | "width" | "length" => "flute_length",
                "point_angle" => "tip_angle",
                "half_angle" => "taper_angle",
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
