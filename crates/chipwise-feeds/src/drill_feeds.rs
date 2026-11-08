//! Bundled drill-table policy. No catalog or filesystem access at runtime.
use crate::models::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

pub const MIN_DRILL_CHIP_PER_LIP_MM: f64 = 0.02;
/// Python's default `:g` formatting is part of table-source diagnostic text.
pub(crate) fn python_g(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    if (-4..6).contains(&exponent) {
        let text = format!(
            "{value:.precision$}",
            precision = (5 - exponent).max(0) as usize
        );
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').into()
        } else {
            text
        }
    } else {
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        format!(
            "{mantissa}e{}{value:02}",
            if exponent < 0 { '-' } else { '+' },
            value = exponent.abs()
        )
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrillFeed {
    pub feed_per_rev_mm: Range,
    pub description: String,
    pub reference: String,
}
impl DrillFeed {
    pub fn text(&self) -> String {
        let r = self.feed_per_rev_mm;
        let values = if r.is_fixed() {
            format!("{:.3}", r.minimum)
        } else {
            format!("{:.3}-{:.3}", r.minimum, r.maximum)
        };
        format!("{values} mm/rev ({})", self.description)
    }
}
fn data() -> &'static Value {
    static TABLE: OnceLock<Value> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("tables/generic_drilling_feeds.json"))
            .expect("bundled drill feed table")
    })
}
pub fn drill_feed_floor(tool: &ToolProfile) -> f64 {
    MIN_DRILL_CHIP_PER_LIP_MM * tool.flutes.max(1) as f64
        / (tool
            .included_angle_deg
            .filter(|v| *v != 0.0)
            .unwrap_or(118.0)
            / 2.0)
            .to_radians()
            .sin()
}
pub fn generic_drill_feed(
    tool: &ToolProfile,
    material_name: &str,
) -> Result<DrillFeed, FeedsError> {
    if tool.family != "drill" {
        return Err(FeedsError::new(format!(
            "the drill feed table covers twist drills, not {}",
            tool.family
        ))
        .with_kind("MissingDrillFeed"));
    }
    if !tool.diameter_mm.is_finite() || tool.diameter_mm <= 0.0 {
        return Err(FeedsError::new(
            "tool.diameter_mm must be finite and positive",
        ));
    }
    if tool.flutes < 1 {
        return Err(FeedsError::new("tool.flutes must be positive"));
    }
    let data = data();
    let tm = tool.tool_material.to_lowercase();
    let material = material_name.to_lowercase();
    let table = &data[&tm];
    if table.is_null() || table["materials"][&material].is_null() {
        return Err(FeedsError::new(format!(
            "no generic drill feed for {material} with {tm} drills"
        ))
        .with_kind("MissingDrillFeed"));
    }
    let diameter_in = tool.diameter_mm / 25.4;
    let lips = tool.flutes.max(1) as f64;
    let (low, high, description) = if tm == "hss" {
        let uppers = table["band_upper_in"]
            .as_array()
            .expect("band upper limits");
        let band = uppers
            .iter()
            .position(|upper| upper.is_null() || diameter_in <= upper.as_f64().unwrap() + 1e-9)
            .unwrap_or(uppers.len() - 1);
        let names: Vec<_> = table["materials"][&material]
            .as_str()
            .unwrap()
            .split('-')
            .map(|code| match code {
                "L" => "light",
                "M" => "medium",
                "H" => "heavy",
                _ => unreachable!(),
            })
            .collect();
        let scale = (diameter_in / table["smallest_in"].as_f64().unwrap()).min(1.0);
        let low = table["rates"][names[0]][band][0].as_f64().unwrap() * scale / 2.0;
        let high = table["rates"][names[names.len() - 1]][band][1]
            .as_f64()
            .unwrap()
            * scale
            / 2.0;
        let rate = if names.len() == 1 {
            names[0].into()
        } else {
            format!("{} to {}", names[0], names[names.len() - 1])
        };
        let scaled = if scale < 1.0 {
            " scaled down to the diameter"
        } else {
            ""
        };
        (low, high, format!("RedLine's HSS drill feeds for a {} mm drill in {material}, {} band{scaled}, {rate}", python_g(tool.diameter_mm), table["band_labels"][band].as_str().unwrap()))
    } else {
        let values: Vec<f64> = table["materials"][&material]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let xs: Vec<f64> = table["diameters_in"]
            .as_array()
            .unwrap()
            .iter()
            .take(values.len())
            .map(|v| v.as_f64().unwrap())
            .collect();
        let feed = interpolated(diameter_in, &xs, &values);
        (
            feed,
            feed,
            format!(
                "RedLine's general-purpose carbide drill feed for a {} mm drill in {material}",
                python_g(tool.diameter_mm)
            ),
        )
    };
    let feed_per_rev_mm = Range {
        minimum: low * 25.4 * lips,
        maximum: high * 25.4 * lips,
    };
    feed_per_rev_mm.validate_positive("drill feed")?;
    Ok(DrillFeed {
        feed_per_rev_mm,
        description,
        reference: data["references"][&tm].as_str().unwrap().into(),
    })
}
fn interpolated(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    if x <= xs[0] {
        return ys[0] * x / xs[0];
    }
    for i in 1..xs.len() {
        if x <= xs[i] {
            return ys[i - 1] + (ys[i] - ys[i - 1]) * (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
        }
    }
    ys[ys.len() - 1]
}
pub fn slowed_feed_reason(result: &CutResult) -> String {
    let use_at = |key: &str| *result.constraint_utilization.get(key).unwrap_or(&0.0);
    if use_at("torque") >= 0.99 {
        return format!(
            "to keep within the spindle's torque ({:.2} of {:.2} N m)",
            result.torque_nm, result.available_torque_nm
        );
    }
    if use_at("power") >= 0.99 {
        return format!(
            "to keep within the spindle's power ({:.2} kW)",
            result.power_kw
        );
    }
    if use_at("thrust") >= 0.99 {
        if let Some(thrust) = result.thrust_force_n {
            return format!("to keep within the machine's thrust limit ({thrust:.0} N)");
        }
    }
    "to keep within the machine's limits".into()
}
