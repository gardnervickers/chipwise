//! The checked work frame and stock envelope, displayed on posted artifacts.

use chipwise_cam::{Bounds, Origin, OriginAxis, OriginXY, OriginZ, Planned, Reference};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) struct SetupContext {
    origin: Origin,
    origin_model: [f64; 3],
    rotation: [[f64; 3]; 3],
    index: usize,
    previous_side: Option<String>,
    side: String,
    wcs: String,
    stock: Option<Bounds>,
    /// `blank`, or `carried` once the earlier setups' paths are planned.
    stock_source: Option<String>,
    part: Bounds,
    grip_depth: Option<f64>,
    flip_note: Option<String>,
    flip_touch_off: Option<String>,
    flip_touch_off_labels: Option<[String; 3]>,
    flip_touch_off_summary: Option<String>,
    flip_jaws: Option<[Bounds; 2]>,
}

impl SetupContext {
    pub(crate) fn find(planned: &Planned, id: &str) -> Option<Self> {
        let (index, setup) = planned
            .job
            .setups
            .iter()
            .enumerate()
            .find(|(_, setup)| setup.id == id)?;
        let geometry = planned.plan["setups"]
            .as_array()?
            .iter()
            .find(|setup| setup["id"] == id)?;
        let stock = Option::<Bounds>::deserialize(&geometry["incoming_stock"]).ok()?;
        let part = serde_json::from_value(geometry["part_bounds"].clone()).ok()?;
        let flip = &geometry["automatic_flip"];
        let touch = &flip["touch_off"];
        let word = |axis: &str, mm: f64| {
            if mm.abs() >= 0.005 {
                format!("{axis}{mm:.2}")
            } else {
                format!("{axis}0")
            }
        };
        let words = touch["x_mm"]
            .as_f64()
            .zip(touch["y_mm"].as_f64())
            .map(|(x, y)| [word("X", x), word("Y", y), "Z0".into()]);
        let flip_touch_off = words.as_ref().and_then(|[wx, wy, wz]| {
            let [x, y, z] = [
                touch["x"].as_str()?,
                touch["y"].as_str()?,
                touch["z"].as_str()?,
            ];
            Some(format!("{wx} = {x}, {wy} = {y}, {wz} = {z}"))
        });
        let flip_touch_off_labels = <[String; 3]>::deserialize(&touch["labels"]).ok();
        let flip_touch_off_summary = words
            .as_ref()
            .zip(flip_touch_off_labels.as_ref())
            .map(|([wx, wy, wz], [x, y, z])| format!("{wx} {x}\n{wy} {y}\n{wz} {z}"));
        let flip_jaws = flip["predecessor"].as_str().and_then(|_| {
            let jaws = geometry["fixtures"]
                .as_array()?
                .iter()
                .filter(|fixture| fixture["kind"] == "vise")
                .map(Bounds::deserialize)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            jaws.try_into().ok()
        });
        Some(Self {
            origin: if flip["predecessor"].is_string() {
                setup.origin
            } else {
                planned.job.origin.unwrap_or(setup.origin)
            },
            origin_model: serde_json::from_value(geometry["origin_model"].clone()).ok()?,
            rotation: serde_json::from_value(geometry["rotation"].clone()).ok()?,
            index,
            previous_side: index
                .checked_sub(1)
                .map(|previous| planned.job.setups[previous].side.clone()),
            side: setup.side.clone(),
            wcs: geometry["work_offset"].as_str()?.into(),
            stock,
            stock_source: geometry["incoming_stock_source"]
                .as_str()
                .map(str::to_owned),
            part,
            grip_depth: geometry["vise"]["gripDepth"].as_f64(),
            flip_note: flip["operator_note"].as_str().map(str::to_owned),
            flip_touch_off,
            flip_touch_off_labels,
            flip_touch_off_summary,
            flip_jaws,
        })
    }

    pub(crate) fn stock_size(&self) -> Option<[f64; 3]> {
        self.stock
            .map(|stock| std::array::from_fn(|axis| stock.max[axis] - stock.min[axis]))
    }

    pub(crate) fn entry_jaw_top(&self) -> Option<f64> {
        if self.index == 0 {
            return None;
        }
        if let Some(jaws) = self.flip_jaws {
            return Some(jaws[0].max[2]);
        }
        let (stock, grip) = self.stock.zip(self.grip_depth)?;
        (grip > 0.0 && grip <= stock.max[2] - stock.min[2]).then_some(stock.min[2] + grip)
    }

    pub(crate) fn operator_note(&self, wcs: &str) -> Option<String> {
        if let Some(note) = &self.flip_note {
            let touch_off = self.flip_touch_off.as_deref()?;
            return Some(format!("Before loading, set {wcs}. {touch_off}. {note}"));
        }
        let previous = self.previous_side.as_deref()?;
        let orientation = if matches!(
            (previous, self.side.as_str()),
            ("top", "bottom") | ("bottom", "top")
        ) {
            "Flip 180 degrees about X. Back edge to front.".into()
        } else {
            format!(
                "Refixture with the {} face up as shown on the sheet.",
                self.side
            )
        };
        let index = self.index + 1;
        Some(format!(
            "{orientation} Set {wcs} using the touch-off below before running setup {index}."
        ))
    }

    pub(crate) fn index(&self) -> usize {
        self.index
    }

    pub(crate) fn stock(&self) -> Option<Bounds> {
        self.stock
    }

    fn reference(&self) -> &'static str {
        match self.origin.reference {
            Reference::Stock => "stock",
            Reference::Part => "part",
        }
    }

    fn selectors(&self) -> (&'static str, &'static str, &'static str) {
        let (x, y) = match self.origin.xy {
            OriginXY::Center => ("center", "center"),
            OriginXY::MinMin => ("min", "min"),
            OriginXY::MaxMin => ("max", "min"),
            OriginXY::MinMax => ("min", "max"),
            OriginXY::MaxMax => ("max", "max"),
        };
        let axis = |pick, fallback| match pick {
            Some(OriginAxis::Min) => "min",
            Some(OriginAxis::Center) => "center",
            Some(OriginAxis::Max) => "max",
            None => fallback,
        };
        let z = match (self.origin.reference, self.origin.z) {
            (Reference::Stock, OriginZ::Top) | (_, OriginZ::StockTop) => "stockTop",
            (Reference::Part, OriginZ::Top) | (_, OriginZ::PartTop) => "partTop",
            (_, OriginZ::Bottom) => "bottom",
            (_, OriginZ::Custom) => "custom",
            (_, OriginZ::Center) => "center",
        };
        (axis(self.origin.x, x), axis(self.origin.y, y), z)
    }

    pub(crate) fn touch_off(&self) -> String {
        if let Some(touch_off) = &self.flip_touch_off {
            return touch_off.clone();
        }
        let at = self.touch_off_point();
        match self
            .origin
            .offset
            .filter(|offset| offset.iter().any(|v| *v != 0.))
        {
            Some(offset) => {
                let shift = offset
                    .iter()
                    .zip(["X", "Y", "Z"])
                    .filter(|(v, _)| **v != 0.)
                    .map(|(v, axis)| format!("{axis}{v:+}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{at}, then shifted {shift} mm")
            }
            None => at,
        }
    }

    fn touch_off_point(&self) -> String {
        if let Some([x, y, z]) = self.origin.custom {
            return format!("Work zero at STEP model X{x} Y{y} Z{z} mm");
        }
        let blank = if self.index == 0 {
            "stock"
        } else {
            "original blank"
        };
        let reference = if self.origin.reference == Reference::Stock {
            blank
        } else {
            "part"
        };
        let (x, y, selected_z) = self.selectors();
        let z = match selected_z {
            "stockTop" if self.index > 0 => "the stock face now up".into(),
            "stockTop" => format!("{blank} top"),
            "partTop" => "part top".into(),
            "bottom" => format!("{reference} bottom"),
            "center" => format!("{reference} middle"),
            _ => format!("{reference} top"),
        };
        let z = if let Some(stock) = self.stock
            && selected_z == "stockTop"
            && stock.max[2].abs() > 0.001
        {
            format!("Touch {z} at Z{:.3} mm", stock.max[2])
        } else if let Some(stock) = self.stock
            && selected_z == "bottom"
            && self.origin.reference == Reference::Stock
            && stock.min[2].abs() > 0.001
        {
            format!("Stock underside is Z{:.3} mm", stock.min[2])
        } else {
            format!("Z0 = {z}")
        };
        let xy = match (x, y) {
            ("center", "center") => "center",
            ("min", "min") => "front-left corner",
            ("max", "min") => "front-right corner",
            ("min", "max") => "back-left corner",
            ("max", "max") => "back-right corner",
            _ => return format!("{z}, X0 = {x} X and Y0 = {y} Y of {reference}"),
        };
        format!("{z}, X0 Y0 = {xy} of {reference}")
    }

    pub(crate) fn add_snapshot_fields(&self, setup: &mut Value) {
        let (x, y, z) = self.selectors();
        setup["origin"] = json!({"reference":self.reference(), "x":x, "y":y, "z":z});
        if let Some(custom) = self.origin.custom {
            setup["origin"]["custom"] = json!(custom);
        }
        if let Some(offset) = self.origin.offset {
            setup["origin"]["offset"] = json!(offset);
        }
        setup["stockSize"] = json!(self.stock_size());
        setup["stockBounds"] = json!(self.stock);
        setup["stockSource"] = json!(self.stock_source);
        setup["partBounds"] = json!(self.part);
        if let Some(z) = self.entry_jaw_top() {
            setup["entryJawTop"] = json!(z);
        }
        setup["frame"] = json!({"originModel":self.origin_model, "rotation":self.rotation});
        setup["wcs"] = json!(self.wcs);
        setup["touchOff"] = json!(self.touch_off());
        if let Some(labels) = &self.flip_touch_off_labels {
            setup["touchOffLabels"] = json!(labels);
        }
        if let Some(summary) = &self.flip_touch_off_summary {
            setup["touchOffSummary"] = json!(summary);
        }
        if let Some(note) = self.operator_note(&self.wcs) {
            setup["operatorNote"] = json!(note);
        }
        if let Some(jaws) = self.flip_jaws {
            setup["flipViseJaws"] = json!(jaws);
        }
    }
}
