//! Workholding authored in the job, resolved in each setup's work frame.
use crate::{Bounds, SetupFixture, Workholding, plan};
use chipwise_geom::{Point3, PointIn};
use chipwise_stockview::{DexelStock, StockView};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FixtureKind {
    Clamp,
    Vise,
    Keepout,
    Box,
}

/// Legacy workholding box in STEP coordinates.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub label: String,
    pub kind: FixtureKind,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Fixtures {
    Legacy(Vec<Fixture>),
    Config(FixtureConfig),
}

impl Default for Fixtures {
    fn default() -> Self {
        Self::Legacy(Vec::new())
    }
}

impl Fixtures {
    /// Whether the setup keeps the automatic vise and its seating parallels.
    /// Keep-outs and boxes add to it; a clamp in the setup, a vise
    /// configuration or legacy boxes define the holding instead.
    pub(crate) fn automatic_vise(&self, setup: &Value) -> bool {
        let (legacy, vise, items) = self.parts();
        let id = setup["id"].as_str().unwrap_or_default();
        setup["workholding"]["source"] == "auto"
            && setup["vise"].is_object()
            && setup["automatic_flip"].is_null()
            && vise.is_none()
            && legacy.is_empty()
            && !items
                .iter()
                .any(|item| item.kind == FixtureKind::Clamp && item.in_setup(id))
    }

    /// The default vise model holds the automatic flip only when nothing
    /// authored defines other holding for it: no vise configuration or
    /// legacy boxes, and no clamp that applies outside the primary setup.
    /// Keep-outs and boxes apply on the flip as on any setup.
    pub(crate) fn supports_automatic_flip_vise(&self, primary: &str) -> bool {
        let (legacy, vise, _) = self.parts();
        legacy.is_empty() && vise.is_none() && self.against_flip(primary).next().is_none()
    }

    fn against_flip<'a>(&'a self, primary: &'a str) -> impl Iterator<Item = &'a FixtureItem> {
        self.parts().2.iter().filter(move |item| {
            item.kind == FixtureKind::Clamp
                && item
                    .setup
                    .as_ref()
                    .is_none_or(|scope| scope.ids().iter().any(|id| id != primary))
        })
    }

    pub(crate) fn authored_workholding(&self) -> Option<Workholding> {
        let (boxes, vise, items) = self.parts();
        if vise.is_some() {
            Some(Workholding::Vise)
        } else if boxes.iter().any(|item| item.kind == FixtureKind::Clamp)
            || items.iter().any(|item| item.kind == FixtureKind::Clamp)
        {
            Some(Workholding::Clamps)
        } else {
            None
        }
    }

    pub(crate) fn effective_grip(&self, fixture: Option<SetupFixture>, height: f64) -> Option<f64> {
        let (_, vise, _) = self.parts();
        match fixture {
            Some(SetupFixture::Clamp | SetupFixture::Plate | SetupFixture::None) => None,
            None if vise.is_none() => None,
            _ => Some(
                vise.and_then(|vise| vise.grip_depth)
                    .unwrap_or_else(|| (0.15 * height).max(6.).min(height / 2.)),
            ),
        }
    }

    pub(crate) fn vise_side_clearance(&self) -> f64 {
        let (_, vise, _) = self.parts();
        vise.map_or_else(vise_clearance, |vise| vise.clearance)
            .max(0.03)
    }

    pub fn push(&mut self, fixture: Fixture) {
        match self {
            Self::Legacy(boxes) => boxes.push(fixture),
            Self::Config(config) => config.model_boxes.push(fixture),
        }
    }

    fn parts(&self) -> (&[Fixture], Option<&Vise>, &[FixtureItem]) {
        match self {
            Self::Legacy(boxes) => (boxes, None, &[]),
            Self::Config(config) => (&config.model_boxes, config.vise.as_ref(), &config.items),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let (boxes, vise, items) = self.parts();
        if boxes.len() + items.len() + usize::from(vise.is_some()) * 2 > 256 {
            return Err("at most 256 fixture boxes are supported".into());
        }
        let mut ids = BTreeSet::new();
        for item in items {
            if item.id.trim().is_empty() || !ids.insert(&item.id) {
                return Err("fixture IDs must be nonempty and unique".into());
            }
            if item
                .name
                .as_ref()
                .is_some_and(|name| name.trim().is_empty())
            {
                return Err(format!("fixture {} needs a nonempty name", item.id));
            }
            if let AppliesTo::Operations(ids) = &item.applies_to
                && ids.iter().any(|id| id.trim().is_empty())
            {
                return Err(format!("fixture {} needs nonempty operation IDs", item.id));
            }
            if item.setup.as_ref().is_some_and(|scope| {
                scope.ids().is_empty() || scope.ids().iter().any(|id| id.trim().is_empty())
            }) {
                return Err(format!("fixture {} needs nonempty setup IDs", item.id));
            }
        }
        for fixture in boxes {
            Bounds {
                min: fixture.min,
                max: fixture.max,
            }
            .validate(&fixture.label)?;
        }
        if let Some(vise) = vise {
            if vise.grip_depth.is_some_and(|n| !(0. ..=1e6).contains(&n)) {
                return Err("vise grip depth must be nonnegative millimetres".into());
            }
            if !(0. ..=1e6).contains(&vise.clearance) {
                return Err("vise side clearance must be nonnegative millimetres".into());
            }
            if !(0. ..=1e6).contains(&vise.under_stock_clearance) {
                return Err("vise clearance under stock must be nonnegative millimetres".into());
            }
            if [vise.jaw_width, vise.jaw_thickness]
                .into_iter()
                .any(|n| !n.is_finite() || !(0.0001..=1e6).contains(&n))
            {
                return Err("vise jaw width and jaw thickness must be positive millimetres".into());
            }
        }
        Ok(())
    }

    /// Validate an authored fixture edit against the same geometry used for planning.
    pub fn validate_for_setup(
        &self,
        part: Bounds,
        frame: &plan::SetupCoordinates,
        fixture: Option<SetupFixture>,
    ) -> Result<(), String> {
        self.validate()?;
        let mut setup = json!({
            "id":"selected work frame",
            "rotation":frame.rotation,
            "origin_model":frame.origin_model,
            "stock":frame.stock,
        });
        resolve(&mut setup, self, fixture, part)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureConfig {
    pub vise: Option<Vise>,
    pub items: Vec<FixtureItem>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub model_boxes: Vec<Fixture>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub enum JawAxis {
    #[default]
    #[serde(alias = "x")]
    X,
    #[serde(alias = "y")]
    Y,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Vise {
    pub grip_depth: Option<f64>,
    /// Verified vertical clearance beneath the stock at the hole exits.
    #[serde(default)]
    pub under_stock_clearance: f64,
    #[serde(default = "vise_clearance")]
    pub clearance: f64,
    #[serde(default = "jaw_width")]
    pub jaw_width: f64,
    #[serde(default)]
    pub axis: JawAxis,
    #[serde(default = "jaw_thickness")]
    pub jaw_thickness: f64,
}

fn vise_clearance() -> f64 {
    1.
}

fn jaw_width() -> f64 {
    150.
}

fn jaw_thickness() -> f64 {
    15.
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum AppliesTo {
    All(All),
    Operations(Vec<String>),
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum All {
    All,
}

impl Default for AppliesTo {
    fn default() -> Self {
        Self::All(All::All)
    }
}

/// `Work` items are in each setup's work frame (height from stock top), so
/// they move with the setup origin. `Model` items are an axis-aligned box in
/// STEP model coordinates (`center`, `size`, `zMin`, `zMax`), fixed to the
/// part: each setup sees the work-frame bounds of its transformed corners.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ItemFrame {
    #[default]
    Work,
    Model,
}

impl ItemFrame {
    fn is_work(&self) -> bool {
        *self == Self::Work
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum SetupScope {
    One(String),
    Many(Vec<String>),
}

impl SetupScope {
    pub fn ids(&self) -> &[String] {
        match self {
            Self::One(id) => std::slice::from_ref(id),
            Self::Many(ids) => ids,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Corner {
    #[serde(rename = "-X-Y")]
    MinMin,
    #[serde(rename = "+X-Y")]
    MaxMin,
    #[serde(rename = "-X+Y")]
    MinMax,
    #[serde(rename = "+X+Y")]
    MaxMax,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Depth {
    All(All),
    Mm(f64),
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FixturePoint {
    Xy([f64; 2]),
    Xyz([f64; 3]),
}

/// Coordinates are in the active setup work frame. Height starts at stock top.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureItem {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub kind: FixtureKind,
    #[serde(default)]
    pub applies_to: AppliesTo,
    /// The setups this item belongs to. Absent means every setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupScope>,
    /// The coordinates the item is given in.
    #[serde(default, skip_serializing_if = "ItemFrame::is_work")]
    pub frame: ItemFrame,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<FixturePoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<FixturePoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z_max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner: Option<Corner>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<Depth>,
}

impl FixtureItem {
    /// Whether the item belongs to the setup with this ID.
    pub fn in_setup(&self, setup: &str) -> bool {
        self.setup
            .as_ref()
            .is_none_or(|scope| scope.ids().iter().any(|id| id == setup))
    }

    pub fn at_part_corner(id: String, corner: Corner, size: [f64; 2], depth: Depth) -> Self {
        Self {
            id,
            name: None,
            kind: FixtureKind::Keepout,
            applies_to: AppliesTo::default(),
            setup: None,
            frame: ItemFrame::Work,
            size: Some(size),
            corner: Some(corner),
            depth: Some(depth),
            center: None,
            min: None,
            max: None,
            height: None,
            z_min: None,
            z_max: None,
        }
    }

    /// Work-frame bounds of a model-frame item. A setup that only permutes
    /// and reverses axes keeps the box exact; a tilted one gets the
    /// conservative work-frame box around its corners.
    fn model_bounds(&self, transform: impl Fn([f64; 3]) -> [f64; 3]) -> Result<Bounds, String> {
        let (Some([x, y]), Some([sx, sy]), Some(z0), Some(z1), None, None, None, None, None) = (
            self.center,
            self.size,
            self.z_min,
            self.z_max,
            self.min.as_ref(),
            self.max.as_ref(),
            self.height,
            self.corner,
            self.depth.as_ref(),
        ) else {
            return Err(format!(
                "fixture {} in model coordinates needs center, size, zMin and zMax only",
                self.id
            ));
        };
        let corners = (0..8).map(|corner: usize| {
            transform([
                x + sx / 2. * if corner & 1 == 0 { -1. } else { 1. },
                y + sy / 2. * if corner & 2 == 0 { -1. } else { 1. },
                if corner & 4 == 0 { z0 } else { z1 },
            ])
        });
        let mut bounds = Bounds {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        };
        for point in corners {
            bounds.min = std::array::from_fn(|axis| bounds.min[axis].min(point[axis]));
            bounds.max = std::array::from_fn(|axis| bounds.max[axis].max(point[axis]));
        }
        bounds.validate(&self.id)
    }

    fn bounds(&self, stock: Bounds, part: Bounds) -> Result<Bounds, String> {
        let invalid = || {
            format!(
                "fixture {} has incomplete or conflicting dimensions",
                self.id
            )
        };
        let has_vertical = self.z_min.is_some()
            || self.z_max.is_some()
            || self.height.is_some()
            || self.depth.is_some();
        let vertical = || match (self.z_min, self.z_max, self.height, self.depth.as_ref()) {
            (Some(lo), Some(hi), None, None) => Ok([lo, hi]),
            (None, None, Some(height), None) => Ok([stock.max[2], stock.max[2] + height]),
            (None, None, None, Some(Depth::Mm(depth)))
                if matches!(self.kind, FixtureKind::Keepout) =>
            {
                Ok([part.max[2] - depth, part.max[2]])
            }
            (None, None, None, None | Some(Depth::All(_)))
                if matches!(self.kind, FixtureKind::Keepout) =>
            {
                Ok([part.min[2].min(stock.min[2]), part.max[2].max(stock.max[2])])
            }
            _ => Err(invalid()),
        };
        let bounds = match (self.min, self.max) {
            (Some(min), Some(max))
                if self.center.is_none() && self.size.is_none() && self.corner.is_none() =>
            {
                match (min, max) {
                    (FixturePoint::Xyz(min), FixturePoint::Xyz(max)) if !has_vertical => {
                        Bounds { min, max }
                    }
                    (FixturePoint::Xy([x0, y0]), FixturePoint::Xy([x1, y1])) => {
                        let [z0, z1] = vertical()?;
                        Bounds {
                            min: [x0, y0, z0],
                            max: [x1, y1, z1],
                        }
                    }
                    _ => return Err(invalid()),
                }
            }
            (None, None) => {
                let [sx, sy] = self.size.ok_or_else(invalid)?;
                let [x, y] = match (self.corner, self.center) {
                    (None, Some(center)) => center,
                    (Some(corner), None) if matches!(self.kind, FixtureKind::Keepout) => [
                        match corner {
                            Corner::MinMin | Corner::MinMax => part.min[0] + sx / 2.,
                            _ => part.max[0] - sx / 2.,
                        },
                        match corner {
                            Corner::MinMin | Corner::MaxMin => part.min[1] + sy / 2.,
                            _ => part.max[1] - sy / 2.,
                        },
                    ],
                    _ => return Err(invalid()),
                };
                let [z0, z1] = vertical()?;
                Bounds {
                    min: [x - sx / 2., y - sy / 2., z0],
                    max: [x + sx / 2., y + sy / 2., z1],
                }
            }
            _ => return Err(invalid()),
        };
        bounds.validate(&self.id)
    }
}

fn transform_bounds(bounds: Bounds, transform: impl Fn([f64; 3]) -> [f64; 3]) -> Bounds {
    // STEP setup frames only permute and reverse axes.
    let a = transform(bounds.min);
    let b = transform(bounds.max);
    Bounds {
        min: std::array::from_fn(|i| a[i].min(b[i])),
        max: std::array::from_fn(|i| a[i].max(b[i])),
    }
}

fn resolved_box(
    id: &str,
    label: &str,
    kind: FixtureKind,
    bounds: Bounds,
    scope: &AppliesTo,
) -> Value {
    json!({
        "id":id, "appliesTo":scope, "label":label, "kind":kind, "source":"job",
        "min":bounds.min, "max":bounds.max,
    })
}

/// The authored items that apply in this setup, in its work frame.
fn authored_items(
    setup: &Value,
    items: &[FixtureItem],
    stock: Bounds,
    part: Bounds,
    transform: impl Fn([f64; 3]) -> [f64; 3],
) -> Result<Vec<Value>, String> {
    let setup_id = setup["id"].as_str().unwrap_or_default();
    let mut boxes = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if !item.in_setup(setup_id) {
            continue;
        }
        let mut resolved = resolved_box(
            &format!("item-{index}"),
            item.name.as_deref().unwrap_or(&item.id),
            item.kind,
            match item.frame {
                ItemFrame::Work => item.bounds(stock, part)?,
                ItemFrame::Model => item.model_bounds(&transform)?,
            },
            &item.applies_to,
        );
        resolved["id"] = json!(item.id);
        boxes.push(resolved);
    }
    Ok(boxes)
}

pub(crate) fn resolve(
    setup: &mut Value,
    fixtures: &Fixtures,
    fixture: Option<SetupFixture>,
    part: Bounds,
) -> Result<(), String> {
    let (legacy, vise, items) = fixtures.parts();
    let has_authored_vise = vise.is_some();
    let default_vise = Vise {
        grip_depth: None,
        under_stock_clearance: 0.0,
        clearance: vise_clearance(),
        jaw_width: jaw_width(),
        axis: JawAxis::X,
        jaw_thickness: jaw_thickness(),
    };
    let vise = match fixture {
        Some(SetupFixture::Vise) => vise.or(Some(&default_vise)),
        Some(SetupFixture::Clamp | SetupFixture::Plate | SetupFixture::None) => None,
        None => vise,
    };
    let transform = plan::setup_transform(setup)?;
    let part = transform_bounds(part, &transform);
    setup["part_bounds"] = json!(part);
    if let Some(holding) = setup.get("automatic_flip") {
        let holding = serde_json::from_value(holding.clone())
            .map_err(|error| format!("Automatic flip workholding: {error}"))?;
        resolve_flip_vise(setup, &holding, part, fixtures.vise_side_clearance())?;
        // Keep-outs scoped to the flip apply in its work frame as well.
        if let Ok(stock) = serde_json::from_value::<Bounds>(setup["stock"].clone()) {
            let scoped = authored_items(setup, items, stock, part, &transform)?;
            if let Some(boxes) = setup["fixtures"].as_array_mut() {
                boxes.extend(scoped);
            }
        }
        return Ok(());
    }
    if legacy.is_empty() && vise.is_none() && items.is_empty() {
        setup["fixtures"] = json!([]);
        return Ok(());
    }
    let stock: Bounds =
        serde_json::from_value(setup["stock"].clone()).map_err(|e| e.to_string())?;
    let mut boxes = Vec::new();
    let all = AppliesTo::default();
    for (index, fixture) in legacy.iter().enumerate() {
        let bounds = transform_bounds(
            Bounds {
                min: fixture.min,
                max: fixture.max,
            },
            &transform,
        );
        boxes.push(resolved_box(
            &format!("fixture-{index}"),
            &fixture.label,
            fixture.kind,
            bounds,
            &all,
        ));
    }
    boxes.extend(authored_items(setup, items, stock, part, &transform)?);
    if let Some(vise) = vise {
        let depth = fixtures
            .effective_grip(fixture, stock.max[2] - stock.min[2])
            .expect("resolved vise");
        setup["vise"] = json!({
            "gripDepth":depth, "jawWidth":vise.jaw_width,
            "axis":vise.axis, "jawThickness":vise.jaw_thickness, "clearance":vise.clearance,
            "underStockClearance":vise.under_stock_clearance,
            "gripDepthSource":if vise.grip_depth.is_some() {"job"} else {"auto"},
        });
        if depth == 0. {
            setup["fixtures"] = json!(boxes);
            return Ok(());
        }
        let grip = stock.min[2] + depth;
        if grip >= stock.max[2] {
            return Err(format!(
                "setup {}: vise grip depth must be less than stock thickness",
                setup["id"]
            ));
        }
        let along = match vise.axis {
            JawAxis::X => 0,
            JawAxis::Y => 1,
        };
        let across = 1 - along;
        let center = (stock.min[along] + stock.max[along]) / 2.;
        for (index, (lo, hi)) in [
            (stock.min[across] - vise.jaw_thickness, stock.min[across]),
            (stock.max[across], stock.max[across] + vise.jaw_thickness),
        ]
        .into_iter()
        .enumerate()
        {
            let mut bounds = stock;
            bounds.min[along] = center - vise.jaw_width / 2.;
            bounds.max[along] = center + vise.jaw_width / 2.;
            bounds.min[across] = lo;
            bounds.max[across] = hi;
            bounds.max[2] = grip;
            let name = format!("Vise jaw {}", index + 1);
            bounds.validate(&name)?;
            let mut jaw = resolved_box(
                &format!("jaw-{index}"),
                &name,
                FixtureKind::Vise,
                bounds,
                &all,
            );
            jaw["source"] = json!(if has_authored_vise { "job" } else { "auto" });
            boxes.push(jaw);
        }
        // Keep the closed jaw surface clear even if the job requests zero clearance.
        let limit = grip + fixtures.vise_side_clearance();
        if limit >= stock.max[2] {
            return Err(
                "vise grip depth and side clearance must leave room below the stock top".into(),
            );
        }
        setup["vise_lowest_side_z"] = json!({"value":limit,"source":"calc","unit":"mm"});
    }
    setup["fixtures"] = json!(boxes);
    Ok(())
}

fn resolve_flip_vise(
    setup: &mut Value,
    holding: &plan::FlipHolding,
    part: Bounds,
    clearance: f64,
) -> Result<(), String> {
    let all = AppliesTo::default();
    let along = match holding.jaw_axis {
        JawAxis::X => 0,
        JawAxis::Y => 1,
    };
    let across = 1 - along;
    let contact = holding.jaw_contact_bounds;
    let center = contact.min[along].midpoint(contact.max[along]);
    let base_z = holding.seat_bounds[0].min[2];
    let jaw_top = part.min[2] + holding.grip_height_mm;
    let mut boxes = Vec::new();
    let mut add_box = |id, label, kind, bounds: Bounds| -> Result<(), String> {
        let mut fixture = resolved_box(id, label, kind, bounds.validate(label)?, &all);
        fixture["source"] = json!("auto");
        boxes.push(fixture);
        Ok(())
    };
    for (id, label, min, max) in [
        (
            "flip-jaw-fixed",
            "Flip fixed vise jaw",
            part.min[across] - jaw_thickness(),
            part.min[across],
        ),
        (
            "flip-jaw-moving",
            "Flip moving vise jaw",
            part.max[across],
            part.max[across] + jaw_thickness(),
        ),
    ] {
        let mut bounds = part;
        bounds.min[along] = center - jaw_width() / 2.;
        bounds.max[along] = center + jaw_width() / 2.;
        bounds.min[across] = min;
        bounds.max[across] = max;
        bounds.min[2] = base_z;
        bounds.max[2] = jaw_top;
        add_box(id, label, FixtureKind::Vise, bounds)?;
    }
    for (id, label, bounds) in [
        (
            "flip-parallel-fixed",
            "Flip seating support 1",
            holding.seat_bounds[0],
        ),
        (
            "flip-parallel-moving",
            "Flip seating support 2",
            holding.seat_bounds[1],
        ),
        ("flip-stop", "Flip end stop", holding.stop_bounds),
    ] {
        add_box(id, label, FixtureKind::Box, bounds)?;
    }
    setup["fixtures"] = json!(boxes);
    setup["vise"] = json!({
        "axis":holding.jaw_axis, "gripDepth":holding.grip_height_mm, "gripDepthSource":"auto",
        "jawWidth":jaw_width(), "jawThickness":jaw_thickness(), "clearance":clearance,
        "underStockClearance": part.min[2] - base_z, "underStockClearanceSource":"auto",
    });
    setup["parallels"] = json!(true);
    setup["vise_lowest_side_z"] = json!({"value":jaw_top + clearance,"source":"calc","unit":"mm"});
    Ok(())
}

#[derive(Debug, Serialize)]
pub(crate) struct FlipSeatingRefusal {
    pub fixture: String,
    pub detail: String,
    pub(crate) face: Option<u64>,
    pub grip_available_mm: Option<f64>,
    pub point_work_mm: Option<[f64; 3]>,
}

/// A replay probe has a grid margin. Also require a checked path programmed
/// to each locator's nominal surface, so a finish skin inside that margin
/// cannot serve as a datum. Any successful cut targeting the face can qualify.
pub(crate) fn verify_flip_preparation(
    setup: &Value,
    predecessor: &Value,
    cutting: &HashSet<String>,
    tolerance: f64,
) -> Result<(), FlipSeatingRefusal> {
    let holding = &setup["automatic_flip"];
    let operations = predecessor["operations"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let cutting_face = |face, required_z: f64, facing| {
        operations.iter().any(|op| {
            if !op["id"].as_str().is_some_and(|id| cutting.contains(id)) {
                return false;
            }
            let allowance = op["params"]["bottom_allowance_mm"]["value"]
                .as_f64()
                .unwrap_or(0.0);
            let resolved_floor = op["params"]["floor_z_mm"]["value"].as_f64();
            let covers = |region: &Value| {
                region["target_faces"]
                    .as_array()
                    .or_else(|| region["faces"].as_array())
                    .is_some_and(|faces| faces.iter().any(|id| id.as_u64() == Some(face)))
            };
            let at_depth = |z: f64| z <= required_z + tolerance + 1e-9;
            match op["kind"].as_str() {
                Some("facing") if facing => covers(op) && resolved_floor.is_some_and(at_depth),
                Some("flat_finish") if facing => {
                    let regions = op["regions"]
                        .as_array()
                        .map_or(std::slice::from_ref(op), Vec::as_slice);
                    regions.iter().any(|region| {
                        let at_floor = |level: &Value, key| {
                            covers(level)
                                && level[key].as_f64().is_some_and(|z| at_depth(z + allowance))
                        };
                        if let Some(levels) = region["flat_levels"].as_array() {
                            levels.iter().any(|level| at_floor(level, "z"))
                        } else {
                            at_floor(region, "floor_z")
                        }
                    })
                }
                Some("outside_profile" | "wall_finish") if !facing => {
                    covers(op) && resolved_floor.is_some_and(|z| at_depth(z + allowance))
                }
                _ => false,
            }
        })
    };
    for required in operations.iter().filter(|op| op["user_authored"] != true) {
        let Some(required_z) = required["flip_preparation_z"].as_f64() else {
            continue;
        };
        let facing = required["kind"] == "facing";
        let locators = if facing {
            vec![(&holding["seat_face"], "Flip seating parallels")]
        } else {
            vec![
                (&holding["jaw_faces"][0], "Flip fixed vise jaw"),
                (&holding["jaw_faces"][1], "Flip moving vise jaw"),
                (&holding["stop_face"], "Flip end stop"),
            ]
        };
        for (face, fixture) in locators {
            if let Some(face) = face.as_u64()
                && !cutting_face(face, required_z, facing)
            {
                let condition = if facing {
                    "a seating cut at the modeled plane"
                } else {
                    "a locating wall cut reaching the required grip depth"
                };
                let primary = predecessor["id"].as_str().unwrap_or("primary");
                return Err(FlipSeatingRefusal {
                    fixture: fixture.into(),
                    detail: format!(
                        "Face {face} needs {condition} at setup {primary} Z{required_z:.2} mm within {tolerance:.2} mm."
                    ),
                    face: Some(face),
                    grip_available_mm: holding["grip_available_mm"].as_f64(),
                    point_work_mm: None,
                });
            }
        }
    }
    Ok(())
}

/// Confirm the primary replay produced material at the locator patches and
/// cleared the fixture bodies. Probe well outside the dexel uncertainty band.
pub(crate) fn verify_flip_seating(
    setup: &Value,
    stock: &DexelStock,
    tolerance: f64,
    center: Option<[f64; 3]>,
) -> Result<(), FlipSeatingRefusal> {
    let setup_error = |detail| FlipSeatingRefusal {
        fixture: "Flip vise".into(),
        detail,
        face: None,
        grip_available_mm: None,
        point_work_mm: None,
    };
    let holding: plan::FlipHolding = serde_json::from_value(setup["automatic_flip"].clone())
        .map_err(|error| setup_error(error.to_string()))?;
    let (work_to_part, _) =
        crate::engine::environment::operation_frame(setup).map_err(setup_error)?;
    let along = match holding.jaw_axis {
        JawAxis::X => 0,
        JawAxis::Y => 1,
    };
    let across = 1 - along;
    let pitch = stock.spacing().into_iter().fold(0., f64::max);
    let margin = 2. * tolerance.max(pitch);
    let spacing = margin.max(0.5);
    let center = center
        .ok_or_else(|| setup_error("Carried stock has no measurable center of volume.".into()))?;
    if !holding.supports(center, margin) {
        return Err(FlipSeatingRefusal {
            fixture: "Flip seating supports".into(),
            detail: format!(
                "The carried stock center at X{:.2} Y{:.2} mm is outside the support polygon or within {margin:.2} mm of its edge.",
                center[0], center[1],
            ),
            face: Some(holding.seat_face),
            grip_available_mm: Some(holding.grip_available_mm),
            point_work_mm: Some(center),
        });
    }
    let check = |fixture: &str, face: u64, points: Vec<[f64; 3]>, expected: bool| {
        let model_points: Vec<_> = points
            .iter()
            .map(|&point| {
                work_to_part
                    .apply_point(PointIn::new(Point3::from_array(point)))
                    .into_inner()
            })
            .collect();
        for (point, occupancy) in points.into_iter().zip(stock.occupied_batch(&model_points)) {
            let detail = match occupancy {
                Ok(occupancy) if occupancy.inside == expected => continue,
                Ok(_) if expected => {
                    format!("Face {face} has insufficient material for contact with the {fixture}.")
                }
                Ok(_) => format!(
                    "Face {face} needs clearance from the {fixture}. Carried stock intersects it."
                ),
                Err(error) => format!(
                    "Could not check carried stock at face {face} against the {fixture}. {error}"
                ),
            };
            return Err(FlipSeatingRefusal {
                fixture: fixture.into(),
                detail,
                face: Some(face),
                grip_available_mm: Some(holding.grip_available_mm),
                point_work_mm: Some(point),
            });
        }
        Ok(())
    };
    let contact = holding.jaw_contact_bounds;
    let [fixed_seat, moving_seat] = holding.seat_bounds;
    let stop_plane = [holding.touch_off.x_mm, holding.touch_off.y_mm][along];
    let stop_inward = if holding.stop_bounds.min[along] < stop_plane {
        1.
    } else {
        -1.
    };
    for (label, face, patch, axis, plane, inward) in [
        (
            "Flip fixed vise jaw",
            holding.jaw_faces[0],
            contact,
            across,
            contact.min[across],
            1.,
        ),
        (
            "Flip moving vise jaw",
            holding.jaw_faces[1],
            contact,
            across,
            contact.max[across],
            -1.,
        ),
        (
            "Flip seating support 1",
            holding.seat_face,
            fixed_seat,
            2,
            fixed_seat.max[2],
            1.,
        ),
        (
            "Flip seating support 2",
            holding.seat_face,
            moving_seat,
            2,
            moving_seat.max[2],
            1.,
        ),
        (
            "Flip end stop",
            holding.stop_face,
            holding.stop_bounds,
            along,
            stop_plane,
            stop_inward,
        ),
    ] {
        let mut witness = patch;
        witness.min[axis] = plane + inward * margin;
        witness.max[axis] = witness.min[axis];
        check(label, face, box_probes(witness, spacing), true)?;
        if axis == 2 {
            // On the seating plane, sample just outside the allowed stock
            // envelope as well. Stay beyond the axial half-cell uncertainty.
            let outside = tolerance.max(pitch / 2.0) + 1e-9;
            witness.min[axis] = plane - inward * outside;
            witness.max[axis] = witness.min[axis];
            check(label, face, box_probes(witness, spacing), false)?;
        }
    }
    for fixture in setup["fixtures"].as_array().into_iter().flatten() {
        let bounds: Bounds = serde_json::from_value(fixture.clone())
            .map_err(|error| setup_error(error.to_string()))?;
        let mut inside = bounds;
        for axis in 0..3 {
            let margin = margin.min(0.5 * (bounds.max[axis] - bounds.min[axis]));
            inside.min[axis] += margin;
            inside.max[axis] -= margin;
        }
        let label = fixture["label"].as_str().unwrap_or("Flip fixture");
        let face = match fixture["id"].as_str() {
            Some("flip-jaw-fixed") => holding.jaw_faces[0],
            Some("flip-jaw-moving") => holding.jaw_faces[1],
            Some("flip-stop") => holding.stop_face,
            _ => holding.seat_face,
        };
        check(label, face, box_probes(inside, spacing.max(1.0)), false)?;
    }
    Ok(())
}

fn box_probes(bounds: Bounds, spacing: f64) -> Vec<[f64; 3]> {
    let [x, y, z] = std::array::from_fn(|axis| {
        let lo = bounds.min[axis];
        let span = bounds.max[axis] - lo;
        let cells = ((span / spacing).ceil() as usize).clamp(1, 64);
        (0..cells).map(move |i| lo + span * (i as f64 + 0.5) / cells as f64)
    });
    let mut points = Vec::with_capacity(x.len() * y.len() * z.len());
    for x in x {
        for y in y.clone() {
            for z in z.clone() {
                points.push([x, y, z]);
            }
        }
    }
    points
}

/// The cutter's below-stock envelope in an axial drill's setup frame.
pub(crate) struct DrillBreakthrough {
    pub center: [f64; 2],
    pub radius: f64,
    pub tip_z: f64,
}

/// Seat the blank on clear edge parallels wherever the default jaws can do so.
pub(crate) fn seat_automatic_vise(
    setup: &mut Value,
    drills: &[DrillBreakthrough],
    tolerance: f64,
) -> Result<(), String> {
    let Some(deepest) = drills.iter().map(|drill| drill.tip_z).reduce(f64::min) else {
        return Ok(());
    };
    let stock: Bounds = serde_json::from_value(setup["stock"].clone())
        .map_err(|error| format!("Automatic vise stock bounds: {error}"))?;
    let [xmin, ymin, bottom] = stock.min;
    let [xmax, ymax, _] = stock.max;
    let margin = 2.0 * tolerance;
    let gap = (bottom - deepest + margin).ceil();
    setup["vise"]["underStockClearance"] = json!(gap);
    setup["vise"]["underStockClearanceSource"] = json!("auto");

    // The default jaws run along X. Reserve the full cutter radius in Y at
    // every exit, then fit the parallels into the two remaining edge strips.
    let max_width = 6.0_f64.min((ymax - ymin) / 4.0);
    let lower = drills.iter().fold(ymin + max_width, |upper, drill| {
        upper.min(drill.center[1] - drill.radius - margin)
    });
    let upper = drills.iter().fold(ymax - max_width, |lower, drill| {
        lower.max(drill.center[1] + drill.radius + margin)
    });
    let fits_parallels = lower - ymin > margin && ymax - upper > margin;
    setup["parallels"] = json!(fits_parallels);
    if !fits_parallels {
        // The jaws can grip a blank with an open underside when no pair of
        // continuous edge supports fits the breakthrough pattern.
        return Ok(());
    }
    let center = xmin.midpoint(xmax);
    let half_length = (xmax - xmin).min(jaw_width()) / 2.0;
    let boxes = setup["fixtures"]
        .as_array_mut()
        .expect("resolved fixture boxes");
    for (index, (lo, hi)) in [(ymin, lower), (upper, ymax)].into_iter().enumerate() {
        let mut parallel = resolved_box(
            &format!("auto-parallel-{index}"),
            &format!("Vise parallel {}", index + 1),
            FixtureKind::Box,
            Bounds {
                min: [center - half_length, lo, bottom - gap],
                max: [center + half_length, hi, bottom],
            },
            &AppliesTo::default(),
        );
        parallel["source"] = json!("auto");
        boxes.push(parallel);
    }
    Ok(())
}

pub(crate) fn applies_to(item: &Value, op: &str) -> bool {
    item["appliesTo"] == "all"
        || item["appliesTo"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == op))
}

pub(crate) fn limit_side_depth(
    setup: &Value,
    geometry: &Value,
    operation: &mut Value,
) -> Option<f64> {
    // Fixed-axis wall and slot paths are clipped against the actual jaw meshes.
    if matches!(geometry["kind"].as_str(), Some("wall_finish" | "slot")) {
        return None;
    }
    let minimum = lowest_side_depth(setup)?;
    let cuts_side = matches!(
        operation["kind"].as_str(),
        Some("contour" | "waterline" | "parallel" | "flat")
    ) || operation["kind"] == "roughing"
        && geometry.get("roughing_bores").is_none();
    if !cuts_side {
        return None;
    }
    let field = if operation["kind"] == "waterline" {
        "bottom_z_mm"
    } else {
        "floor_z_mm"
    };
    if operation[field].as_f64()? >= minimum {
        return None;
    }
    operation[field] = json!(minimum);
    Some(minimum)
}

pub(crate) fn lowest_side_depth(setup: &Value) -> Option<f64> {
    setup["vise_lowest_side_z"]["value"].as_f64()
}

/// Why authored fixtures keep the automatic flip from its vise model, naming
/// each fixture, or None when the flip was not refused for its fixtures.
pub(crate) fn flip_refusal_reason(geometry: &Value, fixtures: &Fixtures) -> Option<String> {
    if geometry["flip_refusal"]["code"] != "flip_fixture_unsupported" {
        return None;
    }
    let primary = geometry["flip_candidate"]["primary_setup"]
        .as_str()
        .unwrap_or("top");
    let (legacy, vise, _) = fixtures.parts();
    let mut names: Vec<String> = fixtures
        .against_flip(primary)
        .map(|item| item.name.clone().unwrap_or_else(|| item.id.clone()))
        .collect();
    names.extend(legacy.iter().map(|fixture| fixture.label.clone()));
    if vise.is_some() {
        names.push("the authored vise".into());
    }
    Some(format!(
        "Automatic flip workholding requires the default vise model, and {} {} it. Scope a clamp to setup {primary}, or add the second setup yourself.",
        names.join(", "),
        if names.len() == 1 {
            "changes"
        } else {
            "change"
        },
    ))
}

/// Readiness blockers for authored fixtures that overlap a setup's stock.
pub(crate) fn plan_blockers(geometry: &Value) -> Vec<Value> {
    let mut blockers = Vec::new();
    for setup in geometry["setups"].as_array().into_iter().flatten() {
        let Ok(stock) = serde_json::from_value::<Bounds>(setup["stock"].clone()) else {
            continue;
        };
        for item in setup["fixtures"].as_array().into_iter().flatten() {
            let (Ok(min), Ok(max)) = (
                serde_json::from_value::<[f64; 3]>(item["min"].clone()),
                serde_json::from_value::<[f64; 3]>(item["max"].clone()),
            ) else {
                continue;
            };
            // Touching the stock, as a clamp or parallel does, is not an overlap.
            let inside = (0..3)
                .all(|axis| min[axis].max(stock.min[axis]) + 1e-3 < max[axis].min(stock.max[axis]));
            if item["source"] == "job" && item["kind"] != "vise" && inside {
                let name = item["label"].as_str().unwrap_or("item");
                let id = &setup["id"];
                blockers.push(json!({
                    "kind":"fixture", "severity":"error",
                    "text":format!("Fixture {name} overlaps the stock in setup {}.", id.as_str().unwrap_or_default()),
                    "target":{"setup":id, "fixture":item["id"]},
                }));
            }
        }
    }
    blockers
}
