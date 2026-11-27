//! The checked work frame and stock envelope, displayed on posted artifacts.

use chipwise_cam::{Origin, OriginXY, OriginZ, Planned, Reference};
use serde_json::{Value, json};

pub(crate) struct SetupContext {
    origin: Origin,
    pub stock_size: [f64; 3],
}

impl SetupContext {
    pub(crate) fn find(planned: &Planned, id: &str) -> Option<Self> {
        let setup = planned.job.setups.iter().find(|setup| setup.id == id)?;
        let geometry = planned.plan["setups"]
            .as_array()?
            .iter()
            .find(|setup| setup["id"] == id)?;
        let [min, max]: [[f64; 3]; 2] =
            serde_json::from_value(json!([geometry["stock"]["min"], geometry["stock"]["max"]]))
                .ok()?;
        Some(Self {
            origin: setup.origin,
            stock_size: std::array::from_fn(|axis| max[axis] - min[axis]),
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
        let z = match (self.origin.reference, self.origin.z) {
            (Reference::Stock, OriginZ::Top) => "stockTop",
            (Reference::Part, OriginZ::Top) => "partTop",
            (_, OriginZ::Bottom) => "bottom",
        };
        (x, y, z)
    }

    pub(crate) fn touch_off(&self) -> String {
        let reference = self.reference();
        let z = match self.origin.z {
            OriginZ::Top => "top",
            OriginZ::Bottom => "bottom",
        };
        let xy = match self.origin.xy {
            OriginXY::Center => "center",
            OriginXY::MinMin => "front-left corner",
            OriginXY::MaxMin => "front-right corner",
            OriginXY::MinMax => "back-left corner",
            OriginXY::MaxMax => "back-right corner",
        };
        format!("Z0 = {reference} {z}, X0 Y0 = {xy} of {reference}")
    }

    pub(crate) fn add_sheet_fields(&self, setup: &mut Value) {
        let (x, y, z) = self.selectors();
        setup["origin"] = json!({"reference":self.reference(), "x":x, "y":y, "z":z});
        setup["stockSize"] = json!(self.stock_size);
        setup["touchOff"] = json!(self.touch_off());
    }
}
