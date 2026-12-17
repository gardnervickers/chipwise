//! Tab dimensions are material dimensions. A pass that travels beyond
//! their reference plane must rise farther to leave the same material.
use chipwise_geom::{
    Point2,
    plane2d::{TabPlacement, TabShape},
};
use chipwise_ops_prismatic::contour::Tabs;
use serde_json::Value;

use super::{count, number, optional_number, params};
use crate::intent::{ProfileTabs, TabPlane};

pub(super) fn resolve(
    value: &Value,
    bottom: f64,
    top: f64,
    cut_z: f64,
    floor_allowance: f64,
    vise_limit: Option<f64>,
) -> Result<Option<ProfileTabs>, String> {
    let Some(requested) = tabs(value)? else {
        return Ok(None);
    };
    let plane = params::tab_plane(value)?.ok_or("Specify tab dimensions and placement.")?;
    let tabs = ProfileTabs { plane, requested };
    let datum = plane.level(bottom, top);
    if !(tabs.requested.height > 0. && tabs.requested.height <= top - bottom) {
        return Err("Choose a positive tab height within the stock thickness.".into());
    }
    if cut_z > datum + 1e-6 {
        let name = match plane {
            TabPlane::StockBottom => "stock bottom",
            TabPlane::StockCenter => "stock center",
        };
        let adjustment = if vise_limit.is_some_and(|limit| limit > datum + 1e-6) {
            format!(
                "The vise depth limit prevents reaching the {name}. Review workholding or turn off holding tabs."
            )
        } else if floor_allowance > 0.0 {
            format!(
                "Clear the floor stock allowance and set the floor to the {name}, or turn off holding tabs."
            )
        } else {
            format!("Set the floor to the {name} or turn off holding tabs.")
        };
        return Err(format!(
            "The contour floor at Z {cut_z:.3} mm leaves a continuous web above the {name} at Z {datum:.3} mm. {adjustment}"
        ));
    }
    Ok(Some(tabs))
}

pub(super) fn lift(tabs: &ProfileTabs, bottom: f64, top: f64, cut_z: f64) -> Tabs {
    let datum = tabs.plane.level(bottom, top);
    let height = tabs.rise_mm();
    let mut pass = tabs.requested.clone();
    pass.height = (datum - cut_z) + height;
    if pass.shape == TabShape::Triangle {
        // Preserve the slope and thus the width on the chosen plane when
        // the profile breaks through or overlaps its opposing cut.
        pass.width *= pass.height / height;
    }
    pass
}

pub(super) fn tabs(value: &Value) -> Result<Option<Tabs>, String> {
    if value.is_null() || params::TABS.decode(Some(value)) == Some(false) {
        return Ok(None);
    }
    let mode = match params::TAB_PLACEMENT.get(value) {
        Some(mode) => mode.as_str().ok_or("Choose how to place the tabs.")?,
        None if params::TAB_SPACING.get(value).is_some() => "spacing",
        None => "auto",
    };
    let placement = match mode {
        "spacing" => TabPlacement::Spacing(number(
            &params::TAB_SPACING,
            params::TAB_SPACING.get(value),
            "tab spacing",
        )?),
        "auto" | "evenly" | "auto evenly" => TabPlacement::Count(count(
            &params::TAB_COUNT,
            params::TAB_COUNT.get(value),
            "tab count",
        )?),
        "positions" | "pick" | "typed" => {
            let positions = params::TAB_POSITIONS
                .get(value)
                .cloned()
                .unwrap_or(Value::Null);
            let points: Vec<[f64; 2]> = serde_json::from_value(positions)
                .map_err(|error| format!("Tab positions must be setup XY coordinates: {error}"))?;
            TabPlacement::Positions(points.into_iter().map(Point2::from_array).collect())
        }
        _ => return Err("Choose automatic spacing or setup XY positions for tabs".into()),
    };
    let width = number(
        &params::TAB_WIDTH,
        params::TAB_WIDTH
            .get(value)
            .or_else(|| params::TAB_WIDTH_MM.get(value)),
        "tab width",
    )?;
    let height = number(
        &params::TAB_HEIGHT,
        params::TAB_HEIGHT
            .get(value)
            .or_else(|| params::TAB_HEIGHT_MM.get(value)),
        "tab height",
    )?;
    let shape = match params::TAB_SHAPE.decode(params::TAB_SHAPE.get(value)) {
        None | Some("rectangle") => TabShape::Rectangle,
        Some("triangle") => TabShape::Triangle,
        Some("trapezoid") => TabShape::Trapezoid {
            rise_per_mm: optional_number(
                &params::TAB_RISE,
                params::TAB_RISE.get(value),
                "tab ramp rise",
                1.,
            )?,
        },
        _ => return Err("Choose rectangular, triangular or ramped tabs".into()),
    };
    Ok(Some(Tabs {
        placement,
        shape,
        width,
        height,
        corner_clearance: optional_number(
            &params::TAB_CORNER_CLEARANCE,
            params::TAB_CORNER_CLEARANCE.get(value),
            "tab corner clearance",
            0.,
        )?,
        seam_clearance: 0.,
        on_finishing: params::TAB_ON_FINISHING
            .decode(params::TAB_ON_FINISHING.get(value))
            .unwrap_or(true),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings() -> Value {
        json!({"count":3, "width":4., "height":2.})
    }

    #[test]
    fn rectangular_bridges_keep_their_thickness_through_breakthrough_and_overlap() {
        let mut value = settings();
        let one_side = resolve(&value, -12., 2., -12.6, 0., None).unwrap().unwrap();
        assert_eq!(one_side.plane, TabPlane::StockBottom);
        let pass = lift(&one_side, -12., 2., -12.6);
        assert_eq!(-12.6 + pass.height, -10.);
        assert_eq!(pass.width, 4.);

        value["plane"] = json!("center");
        let both = resolve(&value, -12., 2., -5.25, 0., None).unwrap().unwrap();
        let pass = lift(&both, -12., 2., -5.25);
        assert_eq!(-5.25 + pass.height, -4.);
        assert_eq!(pass.width, 4.);
        assert_eq!(both.requested.height, 2.);
    }

    #[test]
    fn a_triangular_bridge_keeps_its_width_at_the_reference_plane() {
        let mut value = settings();
        value["plane"] = json!("center");
        value["shape"] = json!("triangle");
        let both = resolve(&value, -12., 2., -5.25, 0., None).unwrap().unwrap();
        for overlap in [0., 0.25, 1.] {
            let pass = lift(&both, -12., 2., -5. - overlap);
            let width_at_plane = pass.width * (pass.height - overlap) / pass.height;
            assert_eq!(width_at_plane, 4.);
        }
    }

    #[test]
    fn the_requested_plane_must_be_reached_and_the_full_thickness_must_fit() {
        let mut value = settings();
        value["plane"] = json!("center");
        for (floor, allowance, vise, why) in [
            (-4.8, 0., None, "continuous web"),
            (-4.8, 0.2, None, "allowance"),
            (-3., 0., Some(-3.), "vise"),
        ] {
            let error = resolve(&value, -12., 2., floor, allowance, vise).unwrap_err();
            assert!(
                error.contains(why) && error.contains("stock center"),
                "{error}"
            );
        }
        assert!(resolve(&value, 0., 1.8, 0.9, 0., None).is_err());
        value["plane"] = json!("unknown");
        assert!(resolve(&value, -12., 2., -12., 0., None).is_err());
    }

    #[test]
    fn only_the_active_placement_drives_the_pattern() {
        let mut value = settings();
        value["spacing_mm"] = json!(18.);
        value["placement"] = json!("auto");
        assert_eq!(
            tabs(&value).unwrap().unwrap().placement,
            TabPlacement::Count(3)
        );
        value["placement"] = json!("spacing");
        assert_eq!(
            tabs(&value).unwrap().unwrap().placement,
            TabPlacement::Spacing(18.)
        );
    }
}
