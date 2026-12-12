//! Evidence for a work envelope that overlaps a machine body at its seat.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Bounds, cutting, engine::environment, plan::r};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Holding {
    Stock,
    Fixtures,
    Vise { jaw_width_mm: f64 },
}

/// Dimensions and the obstructing machine body, in the seated setup frame.
/// No display rounding is applied when deciding which axes are too wide.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineFit {
    body: String,
    support: String,
    clear_width_mm: [Option<f64>; 2],
    envelope: Bounds,
    stock: Bounds,
    holding: Holding,
}

impl MachineFit {
    /// Which stock and workholding are being seated.
    pub fn work(&self) -> String {
        let size = |bounds: Bounds| {
            format!(
                "{} × {} mm",
                r(bounds.max[0] - bounds.min[0]),
                r(bounds.max[1] - bounds.min[1])
            )
        };
        match self.holding {
            Holding::Stock => format!("The stock ({})", size(self.stock)),
            Holding::Fixtures => format!("The stock and fixtures ({})", size(self.envelope)),
            Holding::Vise { jaw_width_mm } => format!(
                "The stock and vise ({}, {} mm vise)",
                size(self.stock),
                r(jaw_width_mm)
            ),
        }
    }

    /// Axis, required width and available width in mm for every side
    /// clearance the seated envelope exceeds.
    pub fn exceeded_widths(&self) -> impl Iterator<Item = (&'static str, f64, f64)> + '_ {
        self.clear_width_mm
            .iter()
            .enumerate()
            .filter_map(|(i, width)| {
                let width = (*width)?;
                let needed = self.envelope.max[i] - self.envelope.min[i];
                (needed > width).then_some((["X", "Y"][i], needed, width))
            })
    }

    /// Which clearances the work exceeds, or a direct overlap if no
    /// side of the seat explains the interference.
    pub fn restriction(&self, machine: &str) -> String {
        let gaps = self
            .exceeded_widths()
            .map(|(axis, _, width)| format!("{} mm clear across {axis}", r(width)))
            .collect::<Vec<_>>();
        if gaps.is_empty() {
            format!("it reaches the {}", self.body)
        } else {
            format!(
                "{machine} leaves {} at the {}",
                gaps.join(" and "),
                self.body
            )
        }
    }
}

pub(crate) fn blocker(
    kinematics: &chipwise_kinematics::MachineModel,
    machine: &str,
    setup_id: &str,
    setup: &Value,
) -> Result<Option<Value>, String> {
    let Some(Err(error)) = environment::table_fit(kinematics, setup)? else {
        return Ok(None);
    };
    let envelope = environment::work_envelope(setup)?;
    let stock = serde_json::from_value(setup["stock"].clone()).map_err(|e| e.to_string())?;
    let holding = match setup["vise"]["jawWidth"].as_f64() {
        Some(jaw_width_mm) => Holding::Vise { jaw_width_mm },
        None if setup["fixtures"]
            .as_array()
            .is_some_and(|items| !items.is_empty()) =>
        {
            Holding::Fixtures
        }
        None => Holding::Stock,
    };
    let fit = MachineFit {
        body: error.body,
        support: error.seat.support,
        clear_width_mm: error.clear_width,
        envelope: Bounds {
            min: envelope.min.to_array(),
            max: envelope.max.to_array(),
        },
        stock,
        holding,
    };
    let mut target = json!({"setup":setup_id});
    if machine != cutting::DEFAULT_MACHINE {
        target["fix"] = json!({"settings":{"machine.profileId":cutting::DEFAULT_MACHINE}});
    }
    let held = fit.work();
    let room = fit.restriction("the machine");
    Ok(Some(json!({
        "kind":"machine_fit", "severity":"warning",
        "text":format!(
            "Setup {setup_id}: {held} don't fit on the {machine} table: {room}. Choose a larger machine or a smaller fixture."
        ),
        "target":target,
        "diagnostic":fit,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_fit_uses_seated_dimensions_before_display_rounding() {
        let mut fit = MachineFit {
            body: "Left cradle".into(),
            support: "Table".into(),
            clear_width_mm: [Some(100.), Some(60.)],
            envelope: Bounds {
                min: [-50., -30., 0.],
                max: [50., 30.00001, 20.],
            },
            stock: Bounds {
                min: [-5., -7., 0.],
                max: [5., 7., 12.],
            },
            holding: Holding::Fixtures,
        };
        assert_eq!(fit.work(), "The stock and fixtures (100 × 60 mm)");
        let wire = serde_json::to_value(&fit).unwrap();
        let restored: MachineFit = serde_json::from_value(wire).unwrap();
        let widths = restored.exceeded_widths().collect::<Vec<_>>();
        assert_eq!(widths.len(), 1);
        assert_eq!(widths[0].0, "Y");
        assert!((widths[0].1 - 60.00001).abs() < 1e-12);
        assert_eq!(widths[0].2, 60.);
        fit.clear_width_mm = [Some(90.), Some(55.)];
        assert_eq!(
            fit.exceeded_widths()
                .map(|(axis, _, _)| axis)
                .collect::<Vec<_>>(),
            ["X", "Y"]
        );
        fit.clear_width_mm = [None, Some(80.)];
        assert!(fit.exceeded_widths().next().is_none());
        assert_eq!(fit.restriction("the mill"), "it reaches the Left cradle");
    }
}
