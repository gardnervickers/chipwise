//! Binding a stage and the authored height rules to the operation chart.
//! Reach estimation and final planning share this interpretation. Backing
//! at a milled exit is bound later, against the actual predecessor stock.

use super::{
    BoreExit, HoleAnchor, HoleKind, HoleStop, Level, OpKind, Operation, PlanOperation, Resolved,
    Slot, Thread, Value, axial_stock, explicit_number, heights, params,
};

/// A drill's reach for tool sizing and cutting data. The calculator wants
/// the shoulder when we target a full cylinder and the tip when a surface
/// limits it. Both projections come from the same stop used for generation.
pub(crate) fn drilling_depth(
    operation: &Operation,
    group: &Value,
    tool: &Value,
    setup: &Value,
    breakthrough: f64,
) -> Result<(f64, &'static str), String> {
    let operation = PlanOperation::unrecorded(operation);
    let heights = heights::resolve_for(operation.kind(), operation.overrides(), setup)?;
    let diameter = crate::job::num(tool, "diameter")?;
    let angle = Some(crate::job::num(tool, "point_angle")?.to_radians());
    let kind = if operation.kind() == OpKind::Spot {
        HoleKind::SpotDrill
    } else {
        HoleKind::Drilling
    };
    let dims = Dimensions::read(
        group,
        operation,
        kind,
        setup["stock"]["min"][2]
            .as_f64()
            .ok_or("The setup stock has no bottom level.")?,
        setup["part_bounds"]["min"][2].as_f64(),
        diameter,
        angle,
        breakthrough,
        heights.as_ref(),
    )?;
    // Calculated fields here can still belong to a previous revision.
    let leave = explicit_number(operation, &params::LEAVE_FLOORS)?
        .or(explicit_number(operation, &params::STOCK_TO_LEAVE)?)
        .unwrap_or_default();
    if kind == HoleKind::SpotDrill {
        let radial = explicit_number(operation, &params::LEAVE_WALLS)?
            .or(explicit_number(operation, &params::STOCK_TO_LEAVE)?)
            .unwrap_or_default();
        let cut = chipwise_ops_prismatic::holes::SpotCut::resolve(
            dims.diameter - 2. * radial,
            diameter,
            angle,
            explicit_number(operation, &params::SPOT_DIAMETER)?,
            dims.tip_depth,
            leave,
        )?;
        return Ok((dims.top - cut.tip_travel_mm, "tip"));
    }
    let point = chipwise_ops_prismatic::holes::point_height(diameter, angle);
    let tip = dims.tip_depth.unwrap_or(dims.depth + point);
    let tip_z = dims.top - tip + leave;
    let full = matches!(
        dims.stop,
        HoleStop::FullDiameter { .. } | HoleStop::Feature | HoleStop::SelectedFloor
    ) && tip >= dims.depth + point;
    Ok(if full {
        (tip_z + point, "full_diameter")
    } else {
        (tip_z, "tip")
    })
}

pub(super) struct Dimensions {
    pub(super) top: f64,
    pub(super) depth: f64,
    pub(super) diameter: f64,
    pub(super) through: bool,
    pub(super) thread_pitch: Option<f64>,
    pub(super) thread: Option<Thread>,
    pub(super) thread_pilot: bool,
    pub(super) tip_depth: Option<f64>,
    pub(super) backing_allowance: Option<f64>,
    pub(super) modeled_floor: Option<f64>,
    pub(super) bottom: Option<f64>,
    pub(super) stop: HoleStop,
}

impl Dimensions {
    pub(super) fn read(
        group: &Value,
        operation: PlanOperation<'_>,
        kind: HoleKind,
        stock_bottom: f64,
        part_bottom: Option<f64>,
        tool_diameter: f64,
        point_angle: Option<f64>,
        breakthrough: f64,
        heights: Option<&Resolved>,
    ) -> Result<Self, String> {
        let top = group["top_z"]
            .as_f64()
            .ok_or("Hole geometry needs a mouth level.")?;
        let spot = matches!(kind, HoleKind::SpotDrill);
        let drill = matches!(kind, HoleKind::Drilling);
        let point_bottom = group["point_bottom_z"].as_f64();
        if point_bottom.is_some() && !drill {
            return Err("Hole points require a drilling cycle and drill tool.".into());
        }
        let feature_through = group["bottom"] == "through" || group["through"] == true;
        let diameter = group["major"]
            .as_f64()
            .or_else(|| group["diameter"].as_f64())
            .or_else(|| point_bottom.map(|_| tool_diameter))
            .ok_or("Hole geometry needs a diameter.")?;
        let floor = group["bottom_z"]
            .as_f64()
            .or_else(|| group["floor_z"].as_f64());
        let depth = if spot {
            floor.map_or(diameter, |z| top - z)
        } else {
            top - floor.ok_or("Hole geometry needs a bottom level.")?
        };
        let selected_floor = match heights
            .filter(|_| point_bottom.is_none())
            .and_then(|h| h.get(Slot::Bottom))
        {
            Some(Level::At(z)) => Some(z),
            Some(Level::Hole { anchor, offset }) => {
                let base = match anchor {
                    HoleAnchor::Top => top,
                    HoleAnchor::Bottom => floor.ok_or("Hole geometry needs a bottom level.")?,
                };
                if base + offset >= top - 1e-9 {
                    return Err("The bottom height is at or above this hole's top.".into());
                }
                Some(base + offset)
            }
            _ => explicit_number(operation, &params::FLOOR_Z)?,
        };
        let thread_pitch = group["pitch"].as_f64();
        let thread = if matches!(kind, HoleKind::Tapping | HoleKind::ThreadMill)
            && (group["thread_depth_mm"].is_number() || kind == HoleKind::ThreadMill)
        {
            let pitch_mm = thread_pitch.ok_or("Recognized thread geometry needs a pitch.")?;
            if explicit_number(operation, &params::PITCH)?
                .is_some_and(|requested| (requested - pitch_mm).abs() > 1e-6)
            {
                return Err("The requested pitch differs from the recognized thread pitch.".into());
            }
            let length = group["thread_depth_mm"].as_f64().unwrap_or(depth);
            let depth_mm = selected_floor.map_or(length, |floor| top - floor);
            if depth_mm <= 0.0 || depth_mm > length + 1e-6 {
                return Err("The selected depth is outside the recognized thread length.".into());
            }
            Some(Thread {
                major_diameter_mm: diameter,
                depth_mm,
                pitch_mm,
            })
        } else {
            None
        };
        let diameter = if group["external"] == true {
            group["minor"]
                .as_f64()
                .ok_or("Set the external root diameter.")?
        } else if thread.is_some() {
            group["start_diameter"]
                .as_f64()
                .ok_or("Recognized thread geometry needs a pilot diameter.")?
        } else {
            diameter
        };
        let through = feature_through
            && selected_floor
                .zip(floor)
                .is_none_or(|(selected, exit)| selected <= exit);
        let explicit_tip = point_bottom.or(explicit_number(operation, &params::DEPTH_Z)?);
        if group["external"] == true && explicit_tip.is_some() {
            return Err(
                "Clear the drill tip depth and set the external thread length with Bottom height."
                    .into(),
            );
        }
        // Spotting has no shoulder to put on a selected floor. Like an
        // explicit tip Z, Bottom positions the point directly.
        let explicit_tip = if spot && let Some(bottom) = selected_floor {
            if explicit_tip.is_some() {
                return Err("Choose either a spot bottom height or an explicit tip depth.".into());
            }
            if bottom >= top - 1e-9 {
                return Err("Set the spot tip below the hole mouth.".into());
            }
            Some(bottom)
        } else {
            explicit_tip
        };
        let chamfer = matches!(
            heights.and_then(|h| h.get(Slot::Bottom)),
            Some(Level::Chamfer { .. })
        );
        if explicit_tip.is_some()
            && (chamfer || drill && heights.is_some_and(|h| h.drill_tip_through_bottom.is_some()))
        {
            return Err(
                "Choose either an explicit tip depth or a drill exit or chamfer depth.".into(),
            );
        }
        let bore_exit = if kind == HoleKind::Bore {
            BoreExit::new(
                heights.and_then(|h| h.drill_tip_through_bottom),
                heights.and_then(|h| h.break_through_depth),
                breakthrough,
            )
        } else {
            BoreExit::Automatic(breakthrough)
        };
        if !matches!(bore_exit, BoreExit::Automatic(_)) {
            if explicit_tip.is_some() {
                return Err("Choose either a bore tip depth or a breakthrough setting.".into());
            }
            if axial_stock(operation)? != 0. {
                return Err(
                    "Remove axial stock to leave before setting the bore breakthrough.".into(),
                );
            }
        }
        let mut backing_allowance = None;
        if let BoreExit::Through(extra) = bore_exit {
            if !feature_through {
                return Err(
                    "Bore breakthrough requires a through hole at every selected location.".into(),
                );
            }
            if selected_floor
                .zip(floor)
                .is_some_and(|(selected, exit)| selected != exit)
            {
                return Err(
                    "Bore breakthrough requires the bottom at each hole's modeled exit.".into(),
                );
            }
            if group["exit_clear_mm"].is_null() {
                if floor.is_some_and(|z| z > stock_bottom) {
                    backing_allowance = Some(extra);
                }
            } else {
                let room = group["exit_clear_mm"]
                    .as_f64()
                    .filter(|clear| clear.is_finite() && *clear >= 0.)
                    .map(crate::cutting::exit_room)
                    .ok_or("Invalid clearance below the bore.")?;
                if extra > room + 1e-9 {
                    return Err(format!(
                        "The bore needs {extra:.3} mm below the hole but only {room:.3} mm is clear."
                    ));
                }
            }
        }
        let depth = selected_floor.map_or(depth, |floor| top - floor);
        let mut stop = if let Some(level_z) = explicit_tip {
            HoleStop::Tip { level_z }
        } else if let BoreExit::Through(extra_mm) = bore_exit {
            HoleStop::BoreThrough { extra_mm }
        } else if matches!(bore_exit, BoreExit::Stop) {
            HoleStop::TipAtBottom
        } else if selected_floor.is_some() {
            HoleStop::SelectedFloor
        } else {
            HoleStop::Feature
        };
        let mut tip_depth = explicit_tip.map(|tip| top - tip);
        let tip_length = chipwise_ops_prismatic::holes::point_height(tool_diameter, point_angle);
        // A height selection moves the desired shoulder, never the modeled
        // end of the blind cavity. The same floor can be implicit or picked.
        let blind_limit = if drill && !feature_through && point_bottom.is_none() {
            match group["bottom"].as_str() {
                Some("drill_point") => group["tip_limit_z"].as_f64().or(floor),
                _ => floor,
            }
            .map(|z| z.max(stock_bottom))
        } else {
            None
        };
        if tip_depth.is_none()
            && !chamfer
            && let Some(limit) = blind_limit
        {
            if top - depth < limit - 1e-6 {
                return Err(
                    "The selected drill bottom is below the blind hole's tip limit.".into(),
                );
            }
            tip_depth = Some((depth + tip_length).min(top - limit));
        }
        // The imported exit owns the clearance measurement. Moving Bottom
        // changes the target, never the position of a bridge or the stock limit.
        let through_limit = if drill && feature_through {
            floor.map(|exit| {
                let room = crate::cutting::through_drill_room(
                    exit,
                    group["exit_clear_mm"].as_f64(),
                    stock_bottom,
                    part_bottom,
                );
                (top - exit, room)
            })
        } else {
            None
        };
        if tip_depth.is_none()
            && let Some((exit, room)) = through_limit
        {
            let requested = depth + (tip_length + if through { breakthrough } else { 0. });
            // Only Automatic may reduce point travel. A selected bottom
            // beyond the limit is itself invalid even with no extra travel.
            tip_depth = Some(requested.min(exit + room).max(depth));
        } else if tip_depth.is_none()
            && through
            && !matches!(
                kind,
                HoleKind::SpotDrill | HoleKind::Tapping | HoleKind::ThreadMill
            )
        {
            let end = top - depth;
            let clearance = group["exit_clear_mm"].as_f64();
            let extra = bore_exit.travel(end, clearance, stock_bottom);
            tip_depth = Some(depth + extra);
        }
        if let Some(Level::Chamfer {
            diameter: by_diameter,
            value,
            offset,
        }) = heights.and_then(|h| h.get(Slot::Bottom))
        {
            if point_angle.is_none() || !matches!(kind, HoleKind::SpotDrill | HoleKind::Drilling) {
                return Err("A chamfer depth needs a pointed spot drill or drill.".into());
            }
            let wanted = if by_diameter {
                value
            } else {
                diameter + 2.0 * value
            };
            if wanted > tool_diameter + 1e-9 {
                return Err(format!(
                    "The chamfer needs a {wanted:.3} mm diameter, wider than the {tool_diameter:.3} mm tool."
                ));
            }
            if by_diameter && wanted <= diameter {
                return Err(format!(
                    "The chamfer diameter must be larger than the {diameter:.3} mm hole."
                ));
            }
            // The point's length scales with diameter: reuse the full tool's tip length.
            let tip = wanted * tip_length / tool_diameter - offset;
            if tip <= 0.0 {
                return Err("The chamfer depth offset lifts the tip above the hole top.".into());
            }
            stop = HoleStop::Chamfer {
                diameter_mm: wanted,
                offset_mm: offset,
            };
            tip_depth = Some(tip);
        }
        if let Some(tip_through) = heights
            .and_then(|h| h.drill_tip_through_bottom)
            .filter(|_| drill)
        {
            // A blind hole has nothing to break through unless one is asked for.
            let extra = if tip_through {
                let extra_mm = heights
                    .and_then(|h| h.break_through_depth)
                    .unwrap_or(if through { breakthrough } else { 0.0 });
                stop = HoleStop::FullDiameter { extra_mm };
                tip_length + extra_mm
            } else {
                stop = HoleStop::TipAtBottom;
                0.0
            };
            let tip = depth + extra;
            let tip_z = top - tip;
            if !through
                && let Some(limit) = blind_limit.or(floor)
                && tip_z < limit - 1e-6
            {
                return Err(format!(
                    "The drill point would extend {:.3} mm past the blind hole's limit. Raise the bottom or choose a shorter point.",
                    limit - tip_z
                ));
            }
            tip_depth = Some(tip);
        }
        if let (Some((exit, room)), Some(tip)) = (through_limit, tip_depth)
            && tip > exit + room + 1e-9
        {
            let extra = tip - exit;
            return Err(format!(
                "The drill tip needs {extra:.3} mm below the hole but only {room:.3} mm is clear."
            ));
        }
        Ok(Self {
            top,
            backing_allowance,
            modeled_floor: if point_bottom.is_some() {
                None
            } else {
                group["axial_site"]["segmentBottomZ"].as_f64().or(floor)
            },
            bottom: if spot {
                floor
            } else {
                selected_floor.or(floor)
            },
            stop,
            depth,
            diameter,
            through,
            thread_pitch,
            thread,
            thread_pilot: group["thread"]["optional_thread"] != true
                && group["thread"]["start_diameter"]
                    .as_f64()
                    .is_some_and(|pilot| (pilot - diameter).abs() < 1e-6),
            tip_depth,
        })
    }
}
