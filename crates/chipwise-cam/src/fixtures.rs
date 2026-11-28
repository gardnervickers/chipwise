//! Workholding authored in the job, resolved in each setup's work frame.
use crate::{Bounds, SetupFixture, Workholding, plan};
use camlib::motion::WorkFrame;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FixtureKind {
    Clamp,
    Vise,
    Parallel,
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
    pub(crate) fn has_parallels(&self) -> bool {
        let (boxes, _, items) = self.parts();
        boxes.iter().any(|item| item.kind == FixtureKind::Parallel)
            || items.iter().any(|item| item.kind == FixtureKind::Parallel)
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

/// Coordinates are in the active setup work frame. Height extends above the
/// stock top, or below the stock bottom for a parallel.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureItem {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub kind: FixtureKind,
    #[serde(default)]
    pub applies_to: AppliesTo,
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
    pub fn at_part_corner(id: String, corner: Corner, size: [f64; 2], depth: Depth) -> Self {
        Self {
            id,
            name: None,
            kind: FixtureKind::Keepout,
            applies_to: AppliesTo::default(),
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
            (None, None, Some(height), None) if self.kind == FixtureKind::Parallel => {
                Ok([stock.min[2] - height, stock.min[2]])
            }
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
    let [x0, y0, z0] = bounds.min;
    let [x1, y1, z1] = bounds.max;
    let footprint = json!({
        "version":1, "units":"mm", "name":id, "boundary_error_mm":0.,
        "components":[{"outer":{"vertices":[[x0,y0,0.],[x1,y0,0.],[x1,y1,0.],[x0,y1,0.]]},"holes":[]}],
        "source":{"label":label, "kind":kind},
    });
    json!({
        "id":id, "appliesTo":scope, "label":label, "kind":kind, "source":"job",
        "min":bounds.min, "max":bounds.max,
        "avoid":{"region":footprint,"top_z_mm":z1},
        "body":{"id":id,"role":"fixture","footprint":footprint,"z_min_mm":z0,"z_max_mm":z1,"z_error_mm":0.},
    })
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
    if legacy.is_empty() && vise.is_none() && items.is_empty() {
        setup["fixtures"] = json!([]);
        return Ok(());
    }
    let stock: Bounds =
        serde_json::from_value(setup["stock"].clone()).map_err(|e| e.to_string())?;
    let mut boxes = Vec::new();
    let all = AppliesTo::default();
    let include_parallel = |kind| {
        kind != FixtureKind::Parallel
            || setup["under_part"]["value"] == "parallels"
            || setup["under_part"].is_null()
    };
    for (index, fixture) in legacy.iter().enumerate() {
        if !include_parallel(fixture.kind) {
            continue;
        }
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
    for (index, item) in items.iter().enumerate() {
        if !include_parallel(item.kind) {
            continue;
        }
        let mut resolved = resolved_box(
            &format!("item-{index}"),
            item.name.as_deref().unwrap_or(&item.id),
            item.kind,
            item.bounds(stock, part)?,
            &item.applies_to,
        );
        resolved["id"] = json!(item.id);
        boxes.push(resolved);
    }
    if let Some(vise) = vise {
        let depth = fixtures
            .effective_grip(fixture, stock.max[2] - stock.min[2])
            .expect("resolved vise");
        setup["vise"] = json!({
            "gripDepth":depth, "jawWidth":vise.jaw_width,
            "axis":vise.axis, "jawThickness":vise.jaw_thickness, "clearance":vise.clearance,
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
        let limit = grip + vise.clearance.max(0.03);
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

pub(crate) fn applicable<'a>(setup: &'a Value, op: &'a str) -> impl Iterator<Item = &'a Value> {
    setup["fixtures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |item| {
            item["appliesTo"] == "all"
                || item["appliesTo"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id == op))
        })
}

pub(crate) fn scene(bodies: Vec<&Value>) -> Value {
    json!({
        "version":1, "units":"mm", "id":"fixtures", "revision":"1",
        "work_to_machine":WorkFrame::identity(), "bodies":bodies, "machine":null,
    })
}

pub(crate) fn limit_side_depth(
    setup: &Value,
    geometry: &Value,
    operation: &mut Value,
) -> Option<f64> {
    let minimum = lowest_side_depth(setup)?;
    let cuts_side = matches!(
        operation["kind"].as_str(),
        Some("roughing" | "contour" | "waterline" | "parallel" | "flat")
    ) || geometry["kind"] == "slot" && slot_reaches_stock_edge(setup, geometry);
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

pub(crate) fn outside_profile_grip_warning(
    setup: &Value,
    floor: f64,
    requested: f64,
) -> Option<String> {
    let limit = lowest_side_depth(setup)?;
    let bottom = setup["part_bounds"]["min"][2].as_f64()?;
    let grip = setup["vise"]["gripDepth"].as_f64()?;
    (requested < limit && floor >= limit && floor > bottom + 1e-6).then(|| {
        format!(
            "Outside profile stops at Z{floor:.2} because the vise grips the bottom {} mm. The part stays attached. Use a second setup, use tabs with plate workholding, or change the workholding.",
            plan::r(grip)
        )
    })
}

pub(crate) fn breakthrough_note(setup: &Value, floor: f64, cut: &str) -> Option<(f64, String)> {
    let bottom = setup["part_bounds"]["min"][2].as_f64()?;
    let depth = bottom - floor;
    (depth > 1e-6).then(|| {
        let buried = setup["stock"]["min"][2]
            .as_f64()
            .is_some_and(|blank| floor >= blank - 1e-6);
        let support = match (buried, setup["under_part"]["value"].as_str()) {
            (true, _) => "The cut remains within the blank.",
            (_, Some("spoilboard")) => "Check that the spoilboard can take this cut.",
            (_, Some("parallels")) => "Keep the breakthrough between the parallels.",
            (_, Some("air")) => "Confirm this air gap above the table and fixtures.",
            _ => "Specify the support under the part and confirm clearance.",
        };
        (
            depth,
            format!("{cut} reaches {depth:.2} mm below the part bottom. {support}"),
        )
    })
}

fn slot_reaches_stock_edge(setup: &Value, geometry: &Value) -> bool {
    let Some(radius) = geometry["width"].as_f64().map(|width| width / 2.) else {
        return false;
    };
    ["a", "b"].into_iter().any(|end| {
        (0..2).any(|axis| {
            let Some(center) = geometry[end][axis].as_f64() else {
                return false;
            };
            setup["stock"]["min"][axis]
                .as_f64()
                .is_some_and(|min| center - radius <= min)
                || setup["stock"]["max"][axis]
                    .as_f64()
                    .is_some_and(|max| center + radius >= max)
        })
    })
}

pub(crate) fn operation_params(
    op: &Value,
    wanted: &Value,
    fixture_clearance: f64,
    vise_limited: bool,
) -> Value {
    let mut params = json!({});
    for (field, overridden, automatic) in [
        (
            "clearance_z_mm",
            wanted.get("clearance_z_mm") == op.get("clearance_z_mm"),
            fixture_clearance > f64::MIN,
        ),
        ("retract_z_mm", false, fixture_clearance > f64::MIN),
        (
            "floor_z_mm",
            wanted.get("floor_z_mm") == op.get("floor_z_mm"),
            vise_limited,
        ),
    ] {
        if let Some(value) = op.get(field) {
            let source = if overridden {
                "override"
            } else if automatic {
                "auto"
            } else {
                "calc"
            };
            params[field] = json!({"value":value,"unit":"mm","source":source});
        }
    }
    if vise_limited {
        params["floor_z_mm"]["note"] = json!("depth limited by vise, finish in setup 2");
    }
    params
}
