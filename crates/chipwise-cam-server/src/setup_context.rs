//! The checked work frame and stock envelope, displayed on posted artifacts.

use chipwise_cam::{Bounds, Origin, OriginAxis, OriginXY, OriginZ, Planned, Reference};
use serde_json::{Value, json};

pub(crate) struct SetupContext {
    origin: Origin,
    pub stock_size: [f64; 3],
    stock: Bounds,
    part: Bounds,
}

impl SetupContext {
    pub(crate) fn find(planned: &Planned, id: &str) -> Option<Self> {
        let setup = planned.job.setups.iter().find(|setup| setup.id == id)?;
        let geometry = planned.plan["setups"]
            .as_array()?
            .iter()
            .find(|setup| setup["id"] == id)?;
        let stock: Bounds = serde_json::from_value(geometry["stock"].clone()).ok()?;
        let part = serde_json::from_value(geometry["part_bounds"].clone()).ok()?;
        Some(Self {
            origin: setup.origin,
            stock_size: std::array::from_fn(|axis| stock.max[axis] - stock.min[axis]),
            stock,
            part,
        })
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
        let reference = self.reference();
        let (x, y, selected_z) = self.selectors();
        let z = match selected_z {
            "stockTop" => "stock top".into(),
            "partTop" => "part top".into(),
            "bottom" => format!("{reference} bottom"),
            _ => format!("{reference} top"),
        };
        let xy = match (x, y) {
            ("center", "center") => "center",
            ("min", "min") => "front-left corner",
            ("max", "min") => "front-right corner",
            ("min", "max") => "back-left corner",
            ("max", "max") => "back-right corner",
            _ => return format!("Z0 = {z}, X0 = {x} X and Y0 = {y} Y of {reference}"),
        };
        format!("Z0 = {z}, X0 Y0 = {xy} of {reference}")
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
        setup["touchOff"] = json!(self.touch_off());
    }
}
