//! The checked work frame and stock envelope, displayed on posted artifacts.

use chipwise_cam::{Bounds, Origin, OriginAxis, OriginXY, OriginZ, Planned, Reference};
use serde_json::{Value, json};

pub(crate) struct SetupContext {
    origin: Origin,
    origin_model: [f64; 3],
    rotation: [[f64; 3]; 3],
    index: usize,
    previous_side: Option<String>,
    side: String,
    wcs: String,
    pub stock_size: [f64; 3],
    stock: Bounds,
    part: Bounds,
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
        let stock: Bounds = serde_json::from_value(geometry["incoming_stock"].clone()).ok()?;
        let part = serde_json::from_value(geometry["part_bounds"].clone()).ok()?;
        Some(Self {
            origin: planned.job.origin.unwrap_or(setup.origin),
            origin_model: serde_json::from_value(geometry["origin_model"].clone()).ok()?,
            rotation: serde_json::from_value(geometry["rotation"].clone()).ok()?,
            index,
            previous_side: index
                .checked_sub(1)
                .map(|previous| planned.job.setups[previous].side.clone()),
            side: setup.side.clone(),
            wcs: geometry["work_offset"].as_str()?.into(),
            stock_size: std::array::from_fn(|axis| stock.max[axis] - stock.min[axis]),
            stock,
            part,
        })
    }

    pub(crate) fn operator_note(&self) -> Option<String> {
        let previous = self.previous_side.as_deref()?;
        let flipped = matches!(
            (previous, self.side.as_str()),
            ("top", "bottom") | ("bottom", "top")
        );
        let orientation = if flipped {
            "Flip 180 degrees about X. Back edge to front.".to_owned()
        } else {
            format!(
                "Refixture with the {} face up as shown on the sheet.",
                self.side
            )
        };
        let index = self.index + 1;
        let mut note = format!("{orientation} Set {} before setup {index}.", self.wcs);
        if flipped && self.origin.custom.is_none() {
            let inverse = match self.selectors() {
                ("min", "min", _) => Some(("front-left", "back-left")),
                ("max", "min", _) => Some(("front-right", "back-right")),
                ("min", "max", _) => Some(("back-left", "front-left")),
                ("max", "max", _) => Some(("back-right", "front-right")),
                _ => None,
            };
            if let Some((now, before)) = inverse {
                note.push_str(&format!(" New {now} was {before}."));
            }
        }
        Some(note)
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
        };
        (axis(self.origin.x, x), axis(self.origin.y, y), z)
    }

    pub(crate) fn touch_off(&self) -> String {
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
            "partTop" if self.index > 0 => "the part face now up".into(),
            "partTop" => "part top".into(),
            "bottom" => format!("{reference} bottom"),
            _ => format!("{reference} top"),
        };
        let z = if selected_z == "stockTop" && self.stock.max[2].abs() > 0.001 {
            format!("Touch {z} at Z{:.3} mm", self.stock.max[2])
        } else if selected_z == "bottom"
            && self.origin.reference == Reference::Stock
            && self.stock.min[2].abs() > 0.001
        {
            format!("Stock underside is Z{:.3} mm", self.stock.min[2])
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
        setup["stockSize"] = json!(self.stock_size);
        setup["stockBounds"] = json!(self.stock);
        setup["partBounds"] = json!(self.part);
        setup["frame"] = json!({"originModel":self.origin_model, "rotation":self.rotation});
        setup["wcs"] = json!(self.wcs);
        setup["touchOff"] = json!(self.touch_off());
        if let Some(note) = self.operator_note() {
            setup["operatorNote"] = json!(note);
        }
    }
}
