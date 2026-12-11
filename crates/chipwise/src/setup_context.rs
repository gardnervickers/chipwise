//! The checked work frame and stock envelope, displayed on posted artifacts.

use chipwise_cam::{Bounds, Origin, OriginAxis, OriginXY, OriginZ, Planned, Reference};
use serde::Deserialize;
use serde_json::{Value, json};

pub struct SetupContext {
    origin: Origin,
    zero_on_a: bool,
    origin_model: [f64; 3],
    rotation: [[f64; 3]; 3],
    index: usize,
    /// The rotation rows of the setup before this one.
    previous_rotation: Option<[[f64; 3]; 3]>,
    face: Option<&'static str>,
    wcs: String,
    stock: Option<Bounds>,
    /// `blank`, or `carried` once the earlier setups' paths are planned.
    stock_source: Option<String>,
    part: Bounds,
    grip_depth: Option<f64>,
}

impl SetupContext {
    pub fn find(planned: &Planned, id: &str) -> Option<Self> {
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
        Some(Self {
            origin: setup.origin,
            zero_on_a: geometry["rotary_line"]["zero_on_a"] == true,
            origin_model: serde_json::from_value(geometry["origin_model"].clone()).ok()?,
            rotation: serde_json::from_value(geometry["rotation"].clone()).ok()?,
            index,
            previous_rotation: match index.checked_sub(1) {
                Some(previous) => Some(planned.job.setups[previous].axes.rows().ok()?),
                None => None,
            },
            face: setup.axes.face(),
            wcs: geometry["work_offset"].as_str()?.into(),
            stock,
            stock_source: geometry["incoming_stock_source"]
                .as_str()
                .map(str::to_owned),
            part,
            grip_depth: geometry["vise"]["gripDepth"].as_f64(),
        })
    }

    pub fn stock_size(&self) -> Option<[f64; 3]> {
        self.stock
            .map(|stock| std::array::from_fn(|axis| stock.max[axis] - stock.min[axis]))
    }

    pub fn entry_jaw_top(&self) -> Option<f64> {
        if self.index == 0 {
            return None;
        }
        let (stock, grip) = self.stock.zip(self.grip_depth)?;
        (grip > 0.0 && grip <= stock.max[2] - stock.min[2]).then_some(stock.min[2] + grip)
    }

    pub fn operator_note(&self, wcs: &str) -> Option<String> {
        let [x0, _, z0] = self.previous_rotation?;
        let [x, _, z] = self.rotation;
        let reversed = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| *a == -b);
        let orientation = if x == x0 && reversed(z, z0) {
            "Flip 180 degrees about X. Back edge to front.".into()
        } else if z == z0 && x != x0 {
            "Turn the part about Z as shown on the sheet, the same face up.".into()
        } else if let Some(face) = self.face {
            format!("Refixture with the {face} face up as shown on the sheet.")
        } else {
            "Refixture as shown on the sheet.".into()
        };
        let index = self.index + 1;
        Some(format!(
            "{orientation} Set {wcs} using the touch-off below before running setup {index}."
        ))
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn stock(&self) -> Option<Bounds> {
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

    pub fn touch_off(&self) -> String {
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
            let model = format!("Work zero at STEP model X{x} Y{y} Z{z} mm");
            if self.zero_on_a {
                let shift = self.origin.offset.unwrap_or_default()[0];
                let end = self.stock.and_then(|stock| {
                    let left = stock.min[0] + shift;
                    let right = stock.max[0] + shift;
                    if left.abs() < 0.001 {
                        Some("left")
                    } else if right.abs() < 0.001 {
                        Some("right")
                    } else {
                        None
                    }
                });
                return match end {
                    Some(end) => {
                        format!("Y0 and Z0 on the A axis. X0 at the {end} stock end. {model}")
                    }
                    None => format!("Y0 and Z0 on the A axis. {model}"),
                };
            }
            return model;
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
        if self.origin.picked.is_some() {
            return format!("{z}, X0 Y0 = centre of the picked feature");
        }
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

    pub fn add_snapshot_fields(&self, setup: &mut Value) {
        let (x, y, z) = self.selectors();
        setup["origin"] = json!({"reference":self.reference(), "x":x, "y":y, "z":z});
        if let Some(custom) = self.origin.custom {
            setup["origin"]["custom"] = json!(custom);
        }
        if let Some(offset) = self.origin.offset {
            setup["origin"]["offset"] = json!(offset);
        }
        if let Some(pick) = self.origin.pick {
            setup["origin"]["pick"] = json!(pick);
            setup["origin"]["picked"] = json!(self.origin.picked);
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
        if let Some(note) = self.operator_note(&self.wcs) {
            setup["operatorNote"] = json!(note);
        }
    }
}
