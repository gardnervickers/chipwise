//! The lead block shared by every toolpath that enters and leaves along its
//! cut: a horizontal arc, a straight segment on its outer end and a vertical
//! arc, for the lead in and for the lead out.

use chipwise_camcore::link::LeadShape;
use serde_json::Value;

use super::spec::params::{
    LEAD_IN_LINE, LEAD_IN_PERPENDICULAR, LEAD_IN_RADIUS, LEAD_IN_SWEEP, LEAD_IN_VERTICAL,
    LEAD_OUT_DIFFERENT, LEAD_OUT_LINE, LEAD_OUT_PERPENDICULAR, LEAD_OUT_RADIUS, LEAD_OUT_SWEEP,
    LEAD_OUT_VERTICAL, LEAD_OVERLAP, Param,
};
use crate::Operation;

/// The leads of one toolpath. `None` is no lead at that end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Leads {
    pub lead_in: Option<LeadShape>,
    pub lead_out: Option<LeadShape>,
    /// Distance in mm a closed finishing pass cuts past its start.
    pub overlap: f64,
}

struct End {
    name: &'static str,
    radius: &'static Param<f64>,
    sweep: &'static Param<f64>,
    line: &'static Param<f64>,
    perpendicular: &'static Param<bool>,
    vertical: &'static Param<f64>,
}

const LEAD_IN: End = End {
    name: "Lead-in",
    radius: &LEAD_IN_RADIUS,
    sweep: &LEAD_IN_SWEEP,
    line: &LEAD_IN_LINE,
    perpendicular: &LEAD_IN_PERPENDICULAR,
    vertical: &LEAD_IN_VERTICAL,
};
const LEAD_OUT: End = End {
    name: "Lead-out",
    radius: &LEAD_OUT_RADIUS,
    sweep: &LEAD_OUT_SWEEP,
    line: &LEAD_OUT_LINE,
    perpendicular: &LEAD_OUT_PERPENDICULAR,
    vertical: &LEAD_OUT_VERTICAL,
};

impl Leads {
    /// Native keys of the lead shapes.
    pub(crate) fn shape_keys() -> [&'static str; 11] {
        [
            LEAD_IN_RADIUS.key(),
            LEAD_IN_SWEEP.key(),
            LEAD_IN_LINE.key(),
            LEAD_IN_PERPENDICULAR.key(),
            LEAD_IN_VERTICAL.key(),
            LEAD_OUT_DIFFERENT.key(),
            LEAD_OUT_RADIUS.key(),
            LEAD_OUT_SWEEP.key(),
            LEAD_OUT_LINE.key(),
            LEAD_OUT_PERPENDICULAR.key(),
            LEAD_OUT_VERTICAL.key(),
        ]
    }

    /// Arc radius used when none is set: half the cutter radius, kept
    /// between 0.25 and 2 mm.
    pub(crate) fn default_radius(cutter_radius: f64) -> f64 {
        (cutter_radius * 0.5).clamp(0.25, 2.0)
    }

    /// Read the lead block of an operation. An arc radius that is not set is
    /// `default_radius`; the other sizes default to none and the sweep to a
    /// quarter circle. The lead out copies the lead in unless it is set apart.
    pub(crate) fn of(operation: &Operation, default_radius: f64) -> Result<Self, String> {
        Self::read(
            |key| {
                operation
                    .overrides
                    .get(key)
                    .or_else(|| operation.params.get(key)?.get("value"))
                    .or_else(|| operation.calculated.as_ref()?.get(key))
                    .filter(|value| !value.is_null())
            },
            default_radius,
        )
    }

    /// Read the lead block through `get`, which finds the value of a native key.
    pub(crate) fn read<'a>(
        get: impl Fn(&'static str) -> Option<&'a Value>,
        default_radius: f64,
    ) -> Result<Self, String> {
        let end = |end: &End| {
            let size = |param: &'static Param<f64>, what: &str, default: f64| match get(param.key())
            {
                None => Ok(default),
                Some(value) => param
                    .decode(Some(value))
                    .filter(|size| *size >= 0.0)
                    .ok_or_else(|| format!("{} {what} must be zero or more.", end.name)),
            };
            let radius = size(end.radius, "radius", default_radius)?;
            let sweep = match get(end.sweep.key()) {
                None => 90.0,
                Some(value) => end
                    .sweep
                    .decode(Some(value))
                    .filter(|sweep| *sweep > 0.0 && *sweep <= 180.0)
                    .ok_or_else(|| {
                        format!(
                            "{} sweep angle must be more than 0° and at most 180°.",
                            end.name
                        )
                    })?,
            };
            let perpendicular = match get(end.perpendicular.key()) {
                None => false,
                Some(value) => end
                    .perpendicular
                    .decode(Some(value))
                    .ok_or_else(|| format!("{} perpendicular line must be on or off.", end.name))?,
            };
            let shape = LeadShape {
                radius,
                sweep: sweep.to_radians(),
                line_length: size(end.line, "line length", 0.0)?,
                perpendicular,
                vertical_radius: size(end.vertical, "vertical radius", 0.0)?,
            };
            // A vertical arc needs an arc or a line to stand on.
            Ok::<_, String>((shape.radius > 0.0 || shape.line_length > 0.0).then_some(shape))
        };
        let lead_in = end(&LEAD_IN)?;
        let different = match get(LEAD_OUT_DIFFERENT.key()) {
            None => false,
            Some(value) => LEAD_OUT_DIFFERENT
                .decode(Some(value))
                .ok_or("Different lead out must be on or off.")?,
        };
        let overlap = match get(LEAD_OVERLAP.key()) {
            None => 0.0,
            Some(value) => LEAD_OVERLAP
                .decode(Some(value))
                .filter(|overlap| *overlap >= 0.0)
                .ok_or("Finishing overlap must be zero or more.")?,
        };
        Ok(Self {
            lead_in,
            lead_out: if different { end(&LEAD_OUT)? } else { lead_in },
            overlap,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(settings: Value) -> Result<Leads, String> {
        Leads::read(|key| settings.get(key), 1.5)
    }

    #[test]
    fn unset_block_is_a_quarter_arc_of_the_default_radius_at_both_ends() {
        let arc = LeadShape {
            radius: 1.5,
            sweep: std::f64::consts::FRAC_PI_2,
            line_length: 0.0,
            perpendicular: false,
            vertical_radius: 0.0,
        };
        assert_eq!(
            read(json!({})).unwrap(),
            Leads {
                lead_in: Some(arc),
                lead_out: Some(arc),
                overlap: 0.0,
            }
        );
    }

    #[test]
    fn lead_out_copies_the_lead_in_until_it_is_set_apart() {
        let settings = json!({
            "lead_in_radius_mm": 3.0, "lead_in_sweep_deg": 45.0, "lead_in_line_mm": 2.0,
            "lead_in_perpendicular": true, "lead_in_vertical_radius_mm": 1.0,
            "lead_out_radius_mm": 0.0, "lead_out_line_mm": 4.0, "lead_overlap_mm": 1.5,
        });
        let leads = read(settings.clone()).unwrap();
        let lead_in = LeadShape {
            radius: 3.0,
            sweep: 45.0_f64.to_radians(),
            line_length: 2.0,
            perpendicular: true,
            vertical_radius: 1.0,
        };
        assert_eq!(leads.lead_in, Some(lead_in));
        assert_eq!(leads.lead_out, Some(lead_in));
        assert_eq!(leads.overlap, 1.5);

        let mut apart = settings;
        apart["lead_out_different"] = json!(true);
        let leads = read(apart).unwrap();
        assert_eq!(leads.lead_in, Some(lead_in));
        assert_eq!(
            leads.lead_out,
            Some(LeadShape {
                radius: 0.0,
                sweep: std::f64::consts::FRAC_PI_2,
                line_length: 4.0,
                perpendicular: false,
                vertical_radius: 0.0,
            })
        );
    }

    #[test]
    fn zero_radius_and_line_is_no_lead_and_bad_values_are_named() {
        let none = read(json!({"lead_in_radius_mm": 0.0})).unwrap();
        assert_eq!((none.lead_in, none.lead_out), (None, None));
        for (settings, message) in [
            (
                json!({"lead_in_radius_mm": -1.0}),
                "Lead-in radius must be zero or more.",
            ),
            (
                json!({"lead_in_sweep_deg": 181.0}),
                "Lead-in sweep angle must be more than 0° and at most 180°.",
            ),
            (
                json!({"lead_out_different": true, "lead_out_line_mm": "long"}),
                "Lead-out line length must be zero or more.",
            ),
            (
                json!({"lead_overlap_mm": -0.5}),
                "Finishing overlap must be zero or more.",
            ),
            (
                json!({"lead_in_perpendicular": 1}),
                "Lead-in perpendicular line must be on or off.",
            ),
        ] {
            assert_eq!(read(settings).unwrap_err(), message);
        }
    }
}
