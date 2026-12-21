//! Workholding authored in the job, resolved in each setup's work frame.
use crate::{Bounds, SetupFixture, Workholding, plan};
use chipwise_finding::{At, Body, Class, Finding, FindingEvidence, Frame, Severity, code};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Look up the authored name in the setup that owns this obstacle.
/// Keep the ID in evidence even when two fixtures have the same label.
pub(crate) fn label<'a>(setup: &'a Value, id: &str) -> Option<&'a str> {
    setup["fixtures"]
        .as_array()?
        .iter()
        .find(|item| item["id"] == id)?["label"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
}

pub(crate) fn description(setup: &Value, id: &str) -> String {
    match label(setup, id) {
        Some(name) => format!("fixture “{name}”"),
        None if id.starts_with("fixture-") => id.to_owned(),
        None => format!("fixture {id}"),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FixtureKind {
    Clamp,
    Vise,
    Keepout,
    Box,
    Mesh,
}

/// Workholding in STEP coordinates. For a body the box is its envelope.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub label: String,
    pub kind: FixtureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<crate::bodies::BodyMesh>,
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
            && vise.is_none()
            && legacy.is_empty()
            && !items
                .iter()
                .any(|item| item.kind == FixtureKind::Clamp && item.in_setup(id))
    }

    /// The holding the authored fixtures imply for one setup, or for the
    /// job when no setup is named. A clamp in one setup never makes
    /// another setup clamped.
    pub(crate) fn authored_workholding(&self, setup: Option<&str>) -> Option<Workholding> {
        let (boxes, vise, items) = self.parts();
        if vise.is_some() {
            Some(Workholding::Vise)
        } else if boxes.iter().any(|item| item.kind == FixtureKind::Clamp)
            || items.iter().any(|item| {
                item.kind == FixtureKind::Clamp && setup.is_none_or(|id| item.in_setup(id))
            })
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

    /// The job's fixtures as one setup sees them: that setup's own vise,
    /// never another setup's.
    pub(crate) fn for_setup(&self, vise: Option<&Vise>) -> Self {
        let (boxes, _, items) = self.parts();
        Self::Config(FixtureConfig {
            vise: vise.cloned(),
            items: items.to_vec(),
            model_boxes: boxes.to_vec(),
        })
    }

    /// The boxes placed in model coordinates.
    pub fn boxes(&self) -> &[Fixture] {
        self.parts().0
    }

    pub(crate) fn remove_body(&mut self) {
        let boxes = match self {
            Self::Legacy(boxes) => boxes,
            Self::Config(config) => &mut config.model_boxes,
        };
        boxes.retain(|item| item.kind != FixtureKind::Mesh);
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
            if let Some(gap) = item.stock_bottom_gap {
                if item.seat != Some(Seat::StockBottom) || item.kind == FixtureKind::Clamp {
                    return Err(format!(
                        "fixture {} needs a stock-bottom seat to set a gap",
                        item.id
                    ));
                }
                if !gap.is_finite() || gap < 0. {
                    return Err(format!(
                        "fixture {} needs a finite, nonnegative gap in mm",
                        item.id
                    ));
                }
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
            if (fixture.kind == FixtureKind::Mesh) != fixture.mesh.is_some() {
                return Err("A mesh fixture needs a selected solid".into());
            }
            if let Some(mesh) = &fixture.mesh {
                mesh.solid()?;
            }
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
            "incoming_stock":frame.stock,
            "gripped_stock":frame.stock,
        });
        // The edit is checked against the part's box; its vertices are not
        // at hand here, and the box contains them.
        resolve_in(&mut setup, self, fixture, part, &Value::Null)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureConfig {
    /// The vise of the one setup a [`Fixtures::for_setup`] view is for.
    /// A job has no vise of its own: each setup sets its own (#45).
    #[serde(skip)]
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
    /// Fit edge supports in the specified gap, clear of drill exits. A
    /// clearance entered on its own describes only an open underside.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parallels: bool,
    #[serde(default = "vise_clearance")]
    pub clearance: f64,
    #[serde(default = "jaw_width")]
    pub jaw_width: f64,
    #[serde(default)]
    pub axis: JawAxis,
    #[serde(default = "jaw_thickness")]
    pub jaw_thickness: f64,
}

impl Vise {
    /// The deepest grip that leaves the side clearance below the top of
    /// stock `height` mm tall; a grip must be less than this.
    pub fn max_grip(&self, height: f64) -> f64 {
        height - self.clearance.max(0.03)
    }

    /// Refuse a set grip that stock `height` mm tall cannot take, naming
    /// the range it can.
    pub fn check_grip(&self, height: f64) -> Result<(), String> {
        let Some(grip) = self.grip_depth else {
            return Ok(());
        };
        let most = self.max_grip(height);
        if grip < most {
            return Ok(());
        }
        Err(format!(
            "The vise grip must be from 0 to under {most:.2} mm: the stock is {height:.2} mm tall and keeps {:.2} mm clear above the jaws",
            height - most
        ))
    }
}

/// What the stock builder must reserve beyond the part at the chuck end.
/// In either case the jaws start at the actual end of the blank.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GripOn {
    #[default]
    ExtraStock,
    ExistingBar,
}

/// A cylindrical support closing over the far end of a coaxial blank.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SupportSleeve {
    /// Outside diameter of the support envelope.
    pub diameter: f64,
    /// Contact length measured in from the end of the blank.
    pub grip: f64,
}

/// A rotary chuck holding the part at the chuck end of the setup's rotary
/// line, and an optional tailstock at the other end. Modelled for collision
/// checks as the boxes round their cylinders.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Chuck {
    /// Outside diameter of the chuck body and its jaws, in mm.
    #[serde(default = "chuck_diameter")]
    pub diameter: f64,
    /// Length of the chuck body behind the stock's end, in mm.
    #[serde(default = "chuck_length")]
    pub length: f64,
    /// How much of the stock's end the jaws hold, in mm. The jaws close
    /// round the bar over this length and keep the tool off it.
    #[serde(default = "chuck_grip")]
    pub grip: f64,
    #[serde(default)]
    pub grip_on: GripOn,
    /// Additional room between the jaws and the part when reserving extra stock.
    #[serde(default = "chuck_stick_out")]
    pub stick_out: f64,
    /// A tailstock supports the other end.
    #[serde(default)]
    pub tailstock: bool,
    /// When the tailstock is mounted, support the OD instead of using a live centre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleeve: Option<SupportSleeve>,
    #[serde(default = "tailstock_diameter")]
    pub tailstock_diameter: f64,
    /// Length of the tailstock beyond the stock's end, in mm.
    #[serde(default = "tailstock_length")]
    pub tailstock_length: f64,
}

fn chuck_diameter() -> f64 {
    125.
}

fn chuck_length() -> f64 {
    60.
}

fn chuck_grip() -> f64 {
    10.
}

fn chuck_stick_out() -> f64 {
    25.
}

fn tailstock_diameter() -> f64 {
    40.
}

fn tailstock_length() -> f64 {
    80.
}

impl Chuck {
    pub fn end_reserve(&self) -> f64 {
        match self.grip_on {
            GripOn::ExtraStock => self.grip + self.stick_out,
            GripOn::ExistingBar => 0.,
        }
    }

    pub fn mounted_sleeve(&self) -> Option<SupportSleeve> {
        self.sleeve.filter(|_| self.tailstock)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (value, name) in [
            (self.diameter, "chuck diameter"),
            (self.length, "chuck length"),
            (self.tailstock_diameter, "tailstock diameter"),
            (self.tailstock_length, "tailstock length"),
        ] {
            if !(value.is_finite() && value > 0. && value <= 1e4) {
                return Err(format!("The {name} must be positive millimetres"));
            }
        }
        if !(self.grip.is_finite() && (0. ..=1e4).contains(&self.grip)) {
            return Err("The chuck grip must be nonnegative millimetres".into());
        }
        if !(self.stick_out.is_finite() && (0. ..=1e4).contains(&self.stick_out)) {
            return Err("The chuck stick-out must be nonnegative millimetres".into());
        }
        if let Some(sleeve) = self.sleeve {
            for (value, name) in [(sleeve.diameter, "outside diameter"), (sleeve.grip, "grip")] {
                if !(value.is_finite() && value > 0. && value <= 1e4) {
                    return Err(format!(
                        "The support sleeve {name} must be positive millimetres"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The blank remains editable when it outgrows the mounted hardware.
    /// As with a clamp overlapping material, hold the affected setup until it fits.
    fn fit_blocker(&self, setup: &str, bar: crate::BarBlank) -> Option<Value> {
        use chipwise_geom::Point3;
        let diameter = 2. * bar.radius;
        let length = Point3::from_array(bar.start).distance(Point3::from_array(bar.end));
        let hold = |fixture: &str, text: String| {
            Some(json!({
                "kind":"fixture", "severity":"error","text":text,
                "target":{"setup":setup, "fixture":fixture},
            }))
        };
        if self.grip > 0. && self.diameter <= diameter {
            return hold(
                "chuck",
                format!(
                    "The chuck diameter must exceed the {diameter:.3} mm bar diameter to enclose the jaws"
                ),
            );
        }
        let sleeve = self.mounted_sleeve();
        if sleeve.is_some_and(|s| s.diameter <= diameter) {
            return hold(
                "tailstock",
                format!("The sleeve OD must exceed the {diameter:.3} mm bar diameter"),
            );
        }
        if self.grip >= length {
            return hold(
                "chuck",
                format!("The chuck grip must be shorter than the {length:.3} mm bar."),
            );
        }
        let held = self.grip + sleeve.map_or(0., |s| s.grip);
        if held >= length {
            return hold(
                "tailstock",
                format!(
                    "The end grips total {held:.3} mm. Leave free length on the {length:.3} mm bar between the supports."
                ),
            );
        }
        None
    }
}

/// A live centre on the bar axis. Its tapered nose ends in a square
/// shoulder where the body is wider than the bar.
#[derive(Serialize, Deserialize)]
pub struct LiveCentre {
    tip: [f64; 3],
    back: [f64; 3],
    radius: f64,
    nose: f64,
    taper: f64,
}

impl LiveCentre {
    /// Axial distance from the point before any material can reach a
    /// given radius. The triangle mesh circumscribes the round tool.
    pub(crate) fn setback(&self, radius: f64) -> f64 {
        self.taper * (radius / self.outer(self.nose)).clamp(0., 1.)
    }

    const SIDES: u32 = 48;

    fn outer(&self, radius: f64) -> f64 {
        radius / chipwise_trig::cos(std::f64::consts::PI / f64::from(Self::SIDES))
    }

    /// One closed mesh, in work coordinates, shared by checks and display.
    pub fn mesh(&self) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        use chipwise_geom::Point3;
        let tip = Point3::from_array(self.tip);
        let back = Point3::from_array(self.back);
        let axis = (back - tip).normalize();
        let u = axis.any_orthonormal_vector();
        let v = axis.cross(u);
        let mut vertices = vec![self.tip, self.back];
        let mut triangles = Vec::new();
        let shoulder = tip + axis * self.taper;
        let mut rings = vec![(shoulder, self.nose)];
        if self.radius > self.nose {
            rings.push((shoulder, self.radius));
        }
        rings.push((back, self.radius));
        let n = Self::SIDES;
        for (ring, (centre, radius)) in rings.into_iter().enumerate() {
            let first = vertices.len() as u32;
            for i in 0..n {
                let angle = std::f64::consts::TAU * (f64::from(i) + 0.5) / f64::from(n);
                let (sin, cos) = chipwise_trig::sin_cos(angle);
                vertices.push((centre + self.outer(radius) * (u * cos + v * sin)).to_array());
                let (a, b) = (first + i, first + (i + 1) % n);
                if ring == 0 {
                    triangles.push([0, b, a]);
                } else {
                    triangles.extend([[a - n, b - n, b], [a - n, b, a]]);
                }
                if centre == back {
                    triangles.push([1, a, b]);
                }
            }
        }
        (vertices, triangles)
    }
}

/// Resolve the holding envelopes from the two actual blank ends in work
/// coordinates. Existing end lands are protected through the full section,
/// including between the jaws. The lands remain part of the stock.
fn chuck_boxes(
    setup: &Value,
    chuck: &Chuck,
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Result<Vec<Value>, String> {
    let line = &setup["rotary_line"];
    let read = |key: &str| {
        serde_json::from_value::<[f64; 3]>(line[key].clone()).map_err(|_| {
            "A chuck holds a setup that turns on the rotary: give it a rotary axis".to_string()
        })
    };
    let (point, direction) = (read("point")?, read("direction")?);
    let along: [f64; 2] = serde_json::from_value(line["along"].clone())
        .map_err(|_| "The setup's rotary line has no stock extent".to_string())?;
    // Two unit vectors square to the line.
    let helper = if direction[0].abs() < 0.9 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = {
        let c = cross(direction, helper);
        let n = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        c.map(|v| v / n)
    };
    let v = cross(direction, u);
    let cylinder = |from: f64, to: f64, radius: f64| {
        let corners: Vec<[f64; 3]> = (0..8)
            .map(|c| {
                let t = if c & 1 == 0 { from } else { to };
                let a = if c & 2 == 0 { -radius } else { radius };
                let b = if c & 4 == 0 { -radius } else { radius };
                transform(std::array::from_fn(|i| {
                    point[i] + t * direction[i] + a * u[i] + b * v[i]
                }))
            })
            .collect();
        Bounds {
            min: std::array::from_fn(|i| {
                corners.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min)
            }),
            max: std::array::from_fn(|i| {
                corners
                    .iter()
                    .map(|p| p[i])
                    .fold(f64::NEG_INFINITY, f64::max)
            }),
        }
    };
    let all = AppliesTo::default();
    // The body and grip share a single displayed cylinder. A live
    // centre has its own tapered mesh for both checks and display.
    let end = |t: f64| transform(std::array::from_fn(|i| point[i] + t * direction[i]));
    let round = |from: f64, to: f64, radius: f64| json!({"start": end(from), "end": end(to), "radius": radius});
    let outer = chuck.diameter / 2.;
    let mut chuck_body = resolved_box(
        "chuck",
        "Chuck",
        FixtureKind::Box,
        cylinder(along[0] - chuck.length, along[0], outer),
        &all,
    );
    chuck_body["cylinder"] = round(along[0] - chuck.length, along[0] + chuck.grip, outer);
    let mut boxes = vec![chuck_body];
    // The chuck protects the whole gripped band, including the gaps
    // between the jaws. Two identical mounts have identical clearance
    // whether the bar was sized explicitly or extended for this grip.
    let bar = line["stock_radius"].as_f64().unwrap_or(0.);
    if chuck.grip > 0. && bar > 0. {
        let mut band = resolved_box(
            "chuck-jaw-band",
            "Chuck grip",
            FixtureKind::Box,
            // Keep protecting the land while an undersized chuck is being edited.
            cylinder(along[0], along[0] + chuck.grip, outer.max(bar)),
            &all,
        );
        band["partOf"] = json!("chuck");
        boxes.push(band);
    }
    if let Some(sleeve) = chuck.mounted_sleeve() {
        let from = along[1] - sleeve.grip;
        let to = along[1] + chuck.tailstock_length;
        let radius = sleeve.diameter / 2.;
        let mut tail = resolved_box(
            "tailstock",
            "OD support sleeve",
            FixtureKind::Box,
            cylinder(from, to, radius.max(bar)),
            &all,
        );
        tail["cylinder"] = round(from, to, radius);
        boxes.push(tail);
    } else if chuck.tailstock {
        let mut tail = resolved_box(
            "tailstock",
            "Tailstock",
            FixtureKind::Box,
            cylinder(
                along[1],
                along[1] + chuck.tailstock_length,
                chuck.tailstock_diameter / 2.,
            ),
            &all,
        );
        let radius = chuck.tailstock_diameter / 2.;
        let nose = if bar > 0. { bar.min(radius) } else { radius };
        // A 60 degree included point up to the bar or body radius. Leave
        // the rest of the specified length for the full-diameter body.
        let taper = (nose * 3_f64.sqrt()).min(chuck.tailstock_length * 0.8);
        tail["liveCentre"] = json!(LiveCentre {
            tip: end(along[1]),
            back: end(along[1] + chuck.tailstock_length),
            radius,
            nose,
            taper,
        });
        boxes.push(tail);
    }
    // Workholding, not an authored keep-out: transfers clear it through the
    // collision checks rather than by rising over it (a wrapped cut's
    // clearance is a cylinder round the axis, not a plane above the chuck).
    for item in &mut boxes {
        item["source"] = json!("chuck");
    }
    Ok(boxes)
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
    /// The stock face it stands on, keeping its height as the stock
    /// changes. A clamp always bears on the stock's top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<Seat>,
    /// Distance in mm from incoming stock bottom to the hard fixture's top
    /// along setup Z. Defaults to zero. Supports in that gap are separate items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_bottom_gap: Option<f64>,
}

/// A stock face an item stands on.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Seat {
    /// On the stock's top, as a toe clamp bears down on it.
    StockTop,
    /// Under the stock's bottom, as a fixture plate holds it up.
    StockBottom,
}

impl FixtureItem {
    /// Stand `bounds` on the stock face the item sits on, keeping its
    /// height; as given when it sits on none.
    fn seated(&self, mut bounds: Bounds, stock: Bounds) -> Bounds {
        let seat = match self.kind {
            FixtureKind::Clamp => Some(Seat::StockTop),
            _ => self.seat,
        };
        let height = bounds.max[2] - bounds.min[2];
        match seat {
            Some(Seat::StockTop) => {
                (bounds.min[2], bounds.max[2]) = (stock.max[2], stock.max[2] + height)
            }
            Some(Seat::StockBottom) => {
                let top = stock.min[2] - self.stock_bottom_gap.unwrap_or(0.);
                (bounds.min[2], bounds.max[2]) = (top - height, top);
            }
            None => {}
        }
        bounds
    }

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
            seat: None,
            stock_bottom_gap: None,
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

/// The box round a model-frame box in a setup's frame. A setup may be
/// tilted to the model (#195), so every corner counts: the two opposite
/// ones are the extremes only when the frame permutes and reverses axes.
fn transform_bounds(bounds: Bounds, transform: impl Fn([f64; 3]) -> [f64; 3]) -> Bounds {
    let corners: [[f64; 3]; 8] = std::array::from_fn(|corner| {
        transform(std::array::from_fn(|axis| {
            if corner >> axis & 1 == 0 {
                bounds.min[axis]
            } else {
                bounds.max[axis]
            }
        }))
    });
    let extreme = |axis: usize, pick: fn(f64, f64) -> f64, start: f64| {
        corners.iter().map(|corner| corner[axis]).fold(start, pick)
    };
    Bounds {
        min: std::array::from_fn(|axis| extreme(axis, f64::min, f64::INFINITY)),
        max: std::array::from_fn(|axis| extreme(axis, f64::max, f64::NEG_INFINITY)),
    }
}

/// [plan::part_extent] for a setup document.
fn part_in_setup(
    part: Bounds,
    vertices: &Value,
    setup: &Value,
    transform: impl Fn([f64; 3]) -> [f64; 3],
) -> Bounds {
    let Ok(rows) = serde_json::from_value::<[[f64; 3]; 3]>(setup["rotation"].clone()) else {
        return transform_bounds(part, &transform);
    };
    let (min, max) = plan::part_extent(&rows, transform, (part.min, part.max), vertices);
    Bounds { min, max }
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
            // Placed in the model or the work frame, it stands on the stock
            // it holds, wherever the stock's faces now are.
            item.seated(
                match item.frame {
                    ItemFrame::Work => item.bounds(stock, part)?,
                    ItemFrame::Model => item.model_bounds(&transform)?,
                },
                stock,
            )
            .validate(&item.id)?,
            &item.applies_to,
        );
        resolved["id"] = json!(item.id);
        if let Some(gap) = item.stock_bottom_gap.filter(|&gap| gap > 0.) {
            resolved["stockBottomGap"] = json!(gap);
        }
        boxes.push(resolved);
    }
    Ok(boxes)
}

/// The stock a setup starts from, whose faces its workholding touches. The
/// geometry stage records the blank; planning replaces it with what the
/// earlier setups left, before anything in the setup is planned (#119).
///
/// `setup["stock"]` is the blank for every setup and answers a different
/// question: where material could be, for heights and clearance. A vise
/// placed from it would sit lower than the real one on a second side.
pub(crate) fn held_stock(setup: &Value) -> Result<Bounds, String> {
    serde_json::from_value(setup["incoming_stock"].clone())
        .map_err(|error| format!("setup entry stock: {error}"))
}

/// The stock as the jaws meet it: [held_stock] with the width that stands
/// within the grip depth of the surface it rests on. A first side that cuts
/// the outside narrower leaves less between the jaws than above them (#179).
pub(crate) fn gripped_stock(setup: &Value) -> Result<Bounds, String> {
    serde_json::from_value(setup["gripped_stock"].clone())
        .map_err(|error| format!("setup gripped stock: {error}"))
}

/// Resolve a setup's fixtures into boxes in its work frame. The vise is
/// placed on [gripped_stock], so this runs again once that is known.
/// Whether the setup's axes run along the model's, so the stock's faces are
/// square to it.
fn square_to_model(setup: &Value) -> bool {
    setup["rotation"].as_array().is_none_or(|rows| {
        rows.iter()
            .flat_map(|row| row.as_array().into_iter().flatten())
            .all(|v| {
                v.as_f64()
                    .is_some_and(|v| v.abs() < 1e-9 || (v.abs() - 1.).abs() < 1e-9)
            })
    })
}

pub(crate) fn resolve(
    setup: &mut Value,
    fixtures: &Fixtures,
    fixture: Option<SetupFixture>,
    part: &crate::Part,
) -> Result<(), String> {
    resolve_in(setup, fixtures, fixture, part.bbox, &part.mesh["positions"])
}

fn resolve_in(
    setup: &mut Value,
    fixtures: &Fixtures,
    fixture: Option<SetupFixture>,
    part: Bounds,
    vertices: &Value,
) -> Result<(), String> {
    resolve_projected(setup, fixtures, fixture, |setup, transform| {
        Ok(part_in_setup(part, vertices, setup, transform))
    })
}

/// The mount is fixed for this setup. Its part bounds were projected when
/// the setup was first resolved on the blank. Only the held stock changed.
pub(crate) fn resolve_carried(
    setup: &mut Value,
    fixtures: &Fixtures,
    fixture: Option<SetupFixture>,
) -> Result<(), String> {
    resolve_projected(setup, fixtures, fixture, |setup, _| {
        serde_json::from_value(setup["part_bounds"].clone())
            .map_err(|error| format!("setup part bounds: {error}"))
    })
}

fn resolve_projected(
    setup: &mut Value,
    fixtures: &Fixtures,
    fixture: Option<SetupFixture>,
    part_bounds: impl FnOnce(&Value, &dyn Fn([f64; 3]) -> [f64; 3]) -> Result<Bounds, String>,
) -> Result<(), String> {
    let (legacy, vise, items) = fixtures.parts();
    let has_authored_vise = vise.is_some();
    let default_vise = Vise {
        grip_depth: None,
        under_stock_clearance: 0.0,
        parallels: false,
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
    // Jaws are placed against the stock's box in the setup's frame. In a
    // setup tilted to the model that box is larger than the stock, so the
    // jaws would sit off its real faces: refuse them rather than check
    // against jaws that are not where the vise would put them (#199).
    if vise.is_some() && !square_to_model(setup) {
        return Err(
            "The vise cannot hold a setup tilted to the model: its jaws would not sit on the \
             stock's faces. Hold the part with clamps, a fixture body or no workholding, or \
             square the setup."
                .into(),
        );
    }
    let transform = plan::setup_transform(setup)?;
    let part = part_bounds(setup, &transform)?;
    setup["part_bounds"] = json!(part);
    let chuck: Option<Chuck> = serde_json::from_value(setup["chuck"].clone())
        .map_err(|error| format!("setup chuck: {error}"))?;
    if vise.is_some() && chuck.is_some() {
        return Err("A setup is held in a vise or a chuck, not both".into());
    }
    if legacy.is_empty() && vise.is_none() && items.is_empty() && chuck.is_none() {
        setup["fixtures"] = json!([]);
        return Ok(());
    }
    // Authored blocks stand on the stock the setup starts from: a toe
    // clamp's height is from the top that is there, and a through keep-out
    // spans the material that is left (#176).
    let stock = held_stock(setup)?;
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
        let mut resolved = resolved_box(
            &format!("fixture-{index}"),
            &fixture.label,
            fixture.kind,
            bounds,
            &all,
        );
        if let Some(mesh) = &fixture.mesh {
            resolved["mesh_model"] = json!(mesh);
        }
        boxes.push(resolved);
    }
    boxes.extend(authored_items(setup, items, stock, part, &transform)?);
    if let Some(chuck) = &chuck {
        chuck.validate()?;
        boxes.extend(chuck_boxes(setup, chuck, &transform)?);
    }
    if let Some(vise) = vise {
        // The jaws grip and seat on the stock that is there.
        let stock = gripped_stock(setup)?;
        let depth = fixtures
            .effective_grip(fixture, stock.max[2] - stock.min[2])
            .expect("resolved vise");
        setup["vise"] = json!({
            "gripDepth":depth,
            "gripDepthMax":plan::r(vise.max_grip(stock.max[2] - stock.min[2])),
            "jawWidth":vise.jaw_width,
            "axis":vise.axis, "jawThickness":vise.jaw_thickness, "clearance":vise.clearance,
            "underStockClearance":vise.under_stock_clearance,
            "gripDepthSource":if vise.grip_depth.is_some() {"job"} else {"auto"},
        });
        if vise.under_stock_clearance > 0. {
            // A gap alone is not evidence that supports were installed.
            setup["parallels"] = json!(false);
        }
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
        // The jaws stand on the vise floor, below the stock by the gap of
        // its parallels.
        let floor = stock.min[2] - vise.under_stock_clearance;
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
            bounds.min[2] = floor;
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
        let mut body = stock;
        body.min[along] = center - vise.jaw_width / 2.;
        body.max[along] = center + vise.jaw_width / 2.;
        body.min[across] = stock.min[across] - vise.jaw_thickness;
        body.max[across] = stock.max[across] + vise.jaw_thickness;
        (body.min[2], body.max[2]) = (floor - vise_body_depth(stock), floor);
        boxes.push(vise_body(body, has_authored_vise));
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

/// How deep the drawn vise body runs below its floor: the stock's own
/// thickness, as the collision model's vise base below the stock is.
fn vise_body_depth(stock: Bounds) -> f64 {
    (stock.max[2] - stock.min[2]).max(1.)
}

/// The vise's body under the stock and jaws, drawn so the jaws stand on
/// something. It is not checked for collisions: the vise base below the
/// stock is, with no clearance of its own (`engine::environment::vise_support`).
fn vise_body(bounds: Bounds, authored: bool) -> Value {
    let mut body = resolved_box(
        "vise-body",
        "Vise body",
        FixtureKind::Vise,
        bounds,
        &AppliesTo::default(),
    );
    body["source"] = json!(if authored { "job" } else { "auto" });
    body["drawnOnly"] = json!(true);
    body
}

/// Whether a resolved fixture item is drawn only, not an obstacle.
pub(crate) fn drawn_only(item: &Value) -> bool {
    item["drawnOnly"] == true
}

/// The cutter's below-stock envelope in an axial drill's setup frame.
pub(crate) struct DrillBreakthrough {
    pub center: [f64; 2],
    pub radius: f64,
    pub tip_z: f64,
}

/// Fit supports around the exits. An authored gap stays fixed even if a
/// later drill needs more room, so the usual base collision still fires.
pub(crate) fn seat_vise(
    setup: &mut Value,
    drills: &[DrillBreakthrough],
    tolerance: f64,
    fixed_gap: Option<f64>,
) -> Result<(), String> {
    let stock = gripped_stock(setup)?;
    let bottom = stock.min[2];
    let margin = 2.0 * tolerance;
    let gap = if let Some(gap) = fixed_gap {
        gap
    } else {
        let Some(deepest) = drills.iter().map(|drill| drill.tip_z).reduce(f64::min) else {
            return Ok(());
        };
        let gap = (bottom - deepest + margin).ceil();
        setup["vise"]["underStockClearance"] = json!(gap);
        setup["vise"]["underStockClearanceSource"] = json!("auto");
        gap
    };
    // The jaws and body now stand on the floor below the parallels.
    let floor = bottom - gap;
    for item in setup["fixtures"].as_array_mut().into_iter().flatten() {
        if item["kind"] != "vise" {
            continue;
        }
        if drawn_only(item) {
            item["min"][2] = json!(floor - vise_body_depth(stock));
            item["max"][2] = json!(floor);
        } else {
            item["min"][2] = json!(floor);
        }
    }

    // Reserve the full cutter radius across the jaws at every exit.
    let along = usize::from(setup["vise"]["axis"] == "Y");
    let across = 1 - along;
    let (xmin, xmax) = (stock.min[along], stock.max[along]);
    let (ymin, ymax) = (stock.min[across], stock.max[across]);
    let max_width = 6.0_f64.min((ymax - ymin) / 4.0);
    let lower = drills.iter().fold(ymin + max_width, |upper, drill| {
        upper.min(drill.center[across] - drill.radius - margin)
    });
    let upper = drills.iter().fold(ymax - max_width, |lower, drill| {
        lower.max(drill.center[across] + drill.radius + margin)
    });
    let fits_parallels = lower - ymin > margin && ymax - upper > margin;
    setup["parallels"] = json!(fits_parallels);
    if !fits_parallels {
        // The jaws can grip a blank with an open underside when no pair of
        // continuous edge supports fits the breakthrough pattern.
        return Ok(());
    }
    let center = xmin.midpoint(xmax);
    let width = setup["vise"]["jawWidth"].as_f64().unwrap_or_else(jaw_width);
    let half_length = (xmax - xmin).min(width) / 2.0;
    let position = |x, y, z| if along == 0 { [x, y, z] } else { [y, x, z] };
    let boxes = setup["fixtures"]
        .as_array_mut()
        .expect("resolved fixture boxes");
    for (index, (lo, hi)) in [(ymin, lower), (upper, ymax)].into_iter().enumerate() {
        let mut parallel = resolved_box(
            &format!("auto-parallel-{index}"),
            &format!("Vise parallel {}", index + 1),
            FixtureKind::Box,
            Bounds {
                min: position(center - half_length, lo, bottom - gap),
                max: position(center + half_length, hi, bottom),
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
    if geometry["kind"] == "slot" || crate::engine::contour::has_walls(geometry) {
        return None;
    }
    let minimum = lowest_side_depth(setup)?;
    // Roughing keeps its floor: below the jaws it cuts only what the part
    // encloses, which the vise does not reach.
    let cuts_side = matches!(
        operation["kind"].as_str(),
        Some("contour" | "waterline" | "parallel" | "flat")
    );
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

pub fn lowest_side_depth(setup: &Value) -> Option<f64> {
    setup["vise_lowest_side_z"]["value"].as_f64()
}

/// When a selected body's enclosing box reaches the stock, test the
/// actual closed surfaces before reporting interference. A failed
/// clearance certificate keeps the original conservative blocker.
fn bodies_clear(
    setup: &Value,
    blank: &crate::Stock,
    bar: Option<crate::BarBlank>,
    stock: Bounds,
    item: &Value,
    fixture: Bounds,
) -> Result<bool, String> {
    use chipwise_contact::clearance::BodyMesh;
    use chipwise_geom::Rigid;
    use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
    let transform = plan::setup_transform(setup)?;
    let in_work = |mut body: crate::bodies::BodyMesh| {
        for point in &mut body.positions {
            *point = transform(*point);
        }
        body.solid()
    };
    let box_mesh =
        |bounds: Bounds| crate::engine::environment::box_mesh(bounds.min.into(), bounds.max.into());
    let holding = if item["kind"] == "mesh" {
        in_work(serde_json::from_value(item["mesh_model"].clone()).map_err(|e| e.to_string())?)?
    } else {
        box_mesh(fixture)?
    };
    if let Some(bar) = bar {
        let cylinder = AnalyticStock::new(
            StockBlank::Cylinder {
                start: transform(bar.start).into(),
                end: transform(bar.end).into(),
                radius: bar.radius,
            },
            0.01,
        )
        .map_err(|error| error.to_string())?;
        let material = cylinder
            .distance_source()
            .map_err(|error| error.to_string())?;
        return Ok(BodyMesh::new(&holding).clear_of(&material, &Rigid::identity(), 0.));
    }
    let material = match blank {
        crate::Stock::Mesh { mesh, .. } => in_work(mesh.clone())?,
        _ => box_mesh(stock)?,
    };
    Ok(BodyMesh::new(&holding).clear_of(BodyMesh::new(&material).source(), &Rigid::identity(), 0.))
}

/// Each mounting must accommodate the original blank.
pub(crate) fn rotary_blockers(
    setups: &[crate::Setup],
    bar: Option<crate::BarBlank>,
) -> impl Iterator<Item = Value> + '_ {
    setups
        .iter()
        .filter(|s| !s.three_axis)
        .filter_map(move |s| s.chuck.as_ref()?.fit_blocker(&s.id, bar?))
}

/// A free block can be intentional. Report a placement warning only when the
/// resolved block is definitely clear of stock and modeled workholding.
pub(crate) fn detached_keep_out_notes(
    geometry: &Value,
    fixtures: &Fixtures,
    blank: &crate::Stock,
    bar: Option<crate::BarBlank>,
) -> Vec<Value> {
    let (_, _, authored) = fixtures.parts();
    let mut notes = Vec::new();
    if authored.is_empty() {
        return notes;
    }
    for setup in geometry["setups"].as_array().into_iter().flatten() {
        let (Some(setup_id), Ok(stock), Ok(blank_bounds), Some(items), Ok(vise_base)) = (
            setup["id"].as_str(),
            held_stock(setup),
            Bounds::deserialize(&setup["stock"]),
            setup["fixtures"].as_array(),
            crate::engine::environment::vise_base(setup),
        ) else {
            continue;
        };
        let vise_base = vise_base.map(|base| Bounds {
            min: base.min.to_array(),
            max: base.max.to_array(),
        });
        for item in authored.iter().filter(|item| {
            matches!(item.kind, FixtureKind::Keepout | FixtureKind::Box)
                && item.seat.is_none()
                && item.in_setup(setup_id)
        }) {
            let Some(resolved) = items
                .iter()
                .find(|resolved| resolved["id"] == item.id && resolved["source"] == "job")
            else {
                continue;
            };
            let Ok(bounds) = Bounds::deserialize(resolved) else {
                continue;
            };
            // Carrying stock can shrink the envelope. A gap from the original
            // solid also certifies a gap from any material carried from it.
            let outside_envelopes = separate(bounds, stock) && separate(bounds, blank_bounds);
            if !outside_envelopes
                && !((bar.is_some() || matches!(blank, crate::Stock::Mesh { .. }))
                    && bodies_clear(setup, blank, bar, blank_bounds, resolved, bounds)
                        .unwrap_or(false))
            {
                continue;
            }
            // Another keep-out alone supplies no evidence of workholding.
            // Other resolved boxes can represent real fixtures, even in a
            // setup with no automatic holding. Treat uncertain overlap as contact.
            if vise_base.is_some_and(|base| !separate(bounds, base))
                || items.iter().any(|fixture| {
                    fixture["id"] != item.id
                        && fixture["kind"] != "keepout"
                        && !Bounds::deserialize(fixture).is_ok_and(|other| separate(bounds, other))
                })
            {
                continue;
            }
            let finding = Finding {
                setup: Some(setup_id.to_owned()),
                at: Some(At {
                    frame: Frame::Setup,
                    xyz: std::array::from_fn(|i| bounds.min[i].midpoint(bounds.max[i])),
                }),
                bounds: Some(chipwise_finding::Bounds {
                    min: bounds.min,
                    max: bounds.max,
                }),
                body: Some(Body::Fixture(item.id.clone())),
                ..Finding::new(
                    code::DETACHED_KEEP_OUT,
                    Class::Inconclusive,
                    Severity::Warning,
                )
            };
            let name = item.name.as_deref().unwrap_or(&item.id);
            notes.push(json!({
                "kind":"detached_keep_out", "severity":finding.severity,
                "text":format!("Keep-out “{name}”. {}", finding.text()),
                "target":{"setup":setup_id, "fixture":item.id, "name":name},
                "diagnostic":{"at":finding.at, "findingEvidence":FindingEvidence::from(&finding)},
            }));
        }
    }
    notes
}

fn separate(a: Bounds, b: Bounds) -> bool {
    // Work-frame stock bounds are rounded in the plan document. Keep a
    // margin for contact at a face, edge or point before reporting a miss.
    const CONTACT_MM: f64 = 1e-3;
    (0..3).any(|i| a.min[i] - b.max[i] > CONTACT_MM || b.min[i] - a.max[i] > CONTACT_MM)
}

/// Readiness blockers for authored fixtures that overlap a setup's stock.
pub(crate) fn plan_blockers(
    geometry: &Value,
    blank: &crate::Stock,
    bar: Option<crate::BarBlank>,
) -> Vec<Value> {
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
                if (bar.is_some()
                    || item["kind"] == "mesh"
                    || matches!(blank, crate::Stock::Mesh { .. }))
                    && bodies_clear(setup, blank, bar, stock, item, Bounds { min, max })
                        .unwrap_or(false)
                {
                    continue;
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_out_placement_distinguishes_round_stock_and_fixture_contact() {
        let stock = Bounds {
            min: [-10., -5., -5.],
            max: [10., 5., 5.],
        };
        let mut setup = json!({"id":"top", "origin_model":[0.,0.,0.],
            "rotation":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]], "stock":stock, "incoming_stock":stock});
        let fixtures = serde_json::from_value(json!({"items":[
            {"id":"corner","kind":"box","center":[0.,4.6],"size":[1.,0.4],"zMin":4.2,"zMax":4.8},
            {"id":"tangent","kind":"keepout","center":[0.,3.5],"size":[1.,1.],"zMin":4.,"zMax":4.5},
            {"id":"inside","kind":"keepout","center":[0.,1.],"size":[1.,1.],"zMin":1.,"zMax":2.},
            {"id":"fixture-contact","kind":"keepout","center":[11.5,0.],"size":[1.,1.],"zMin":0.,"zMax":1.}
        ]})).unwrap();
        let (_, _, items) = Fixtures::parts(&fixtures);
        let mut resolved =
            authored_items(&setup, items, stock, stock, std::convert::identity).unwrap();
        // In this isolated geometry, the modeled fixture touches only the
        // end of the test block at X12. Stock ends at X10.
        resolved.push(resolved_box(
            "holding",
            "Fixture",
            FixtureKind::Box,
            Bounds {
                min: [12., -1., -1.],
                max: [13., 1., 1.],
            },
            &AppliesTo::default(),
        ));
        setup["fixtures"] = json!(resolved);
        let bar = crate::BarBlank {
            start: [-10., 0., 0.],
            end: [10., 0., 0.],
            radius: 5.,
        };
        let round = crate::Stock::Round {
            axis: crate::BarAxis::X,
            diameter: crate::Size::Fixed(10.),
            length: crate::Size::Fixed(20.),
            stick_out: [0.; 2],
            place: None,
        };
        let geometry = json!({"setups":[setup]});
        // Without a certificate the envelope remains authoritative.
        assert!(detached_keep_out_notes(&geometry, &fixtures, &round, None).is_empty());
        assert_eq!(plan_blockers(&geometry, &round, None).len(), 3);
        let notes = detached_keep_out_notes(&geometry, &fixtures, &round, Some(bar));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0]["target"]["fixture"], "corner");
        let blockers = plan_blockers(&geometry, &round, Some(bar));
        assert_eq!(blockers.len(), 2, "{blockers:?}");
        assert_eq!(blockers[0]["target"]["fixture"], "tangent");
        assert_eq!(blockers[1]["target"]["fixture"], "inside");

        // Tilt the bar 30° to the setup box, preserving the same work boxes.
        let mut tilted = geometry;
        let c = 3_f64.sqrt() * 0.5;
        let setup = &mut tilted["setups"][0];
        setup["rotation"] = json!([[c, 0., 0.5], [0., 1., 0.], [-0.5, 0., c]]);
        let [x, z] = [10. * c + 2.5, 5. + 5. * c];
        setup["stock"] = json!({"min":[-x,-5.,-z],"max":[x,5.,z]});
        setup["incoming_stock"] = setup["stock"].clone();
        let notes = detached_keep_out_notes(&tilted, &fixtures, &round, Some(bar));
        let blockers = plan_blockers(&tilted, &round, Some(bar));
        assert!(notes.iter().any(|row| row["target"]["fixture"] == "corner"));
        assert!(
            blockers
                .iter()
                .all(|row| row["target"]["fixture"] != "corner")
        );
        assert!(
            blockers
                .iter()
                .any(|row| row["target"]["fixture"] == "inside")
        );
    }

    #[test]
    fn keep_out_placement_uses_the_modeled_vise_base() {
        let stock = Bounds {
            min: [-100., -10., -20.],
            max: [100., 10., 0.],
        };
        let mut setup = json!({"id":"top", "origin_model":[0.,0.,0.],
            "rotation":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]], "stock":stock,
            "incoming_stock":stock,"gripped_stock":stock});
        let fixtures = serde_json::from_value(json!({"items":[
            {"id":"base-contact","kind":"keepout","center":[95.,0.],"size":[4.,4.],"zMin":-35.,"zMax":-30.},
            {"id":"gap","kind":"keepout","center":[110.,0.],"size":[4.,4.],"zMin":-35.,"zMax":-30.}
        ]})).unwrap();
        resolve_in(
            &mut setup,
            &fixtures,
            Some(SetupFixture::Vise),
            stock,
            &Value::Null,
        )
        .unwrap();
        let body = setup["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "vise-body")
            .unwrap();
        assert!(body["max"][0].as_f64().unwrap() < 93., "{body}");
        let blank = crate::Stock::Bounds {
            min: stock.min,
            max: stock.max,
        };
        let notes = detached_keep_out_notes(&json!({"setups":[setup]}), &fixtures, &blank, None);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0]["target"]["fixture"], "gap");
    }

    /// A later setup's authored blocks follow the stock it starts from, not
    /// the blank: a first side that took 2 mm off this side's top puts a
    /// toe clamp 2 mm lower (#176).
    #[test]
    fn authored_blocks_stand_on_the_stock_the_setup_starts_from() {
        let blank = Bounds {
            min: [0., 0., -20.],
            max: [100., 60., 0.],
        };
        let carried = Bounds {
            max: [100., 60., -2.],
            ..blank
        };
        let part = Bounds {
            min: [10., 10., -18.],
            max: [90., 50., -5.],
        };
        let fixtures: Fixtures = serde_json::from_value(json!({"items":[
            {"id":"toe","kind":"clamp","center":[0.0,30.0],"size":[40.0,20.0],"height":15.0},
            {"id":"through","kind":"keepout","center":[50.0,30.0],"size":[10.0,10.0],"depth":"all"},
        ]}))
        .unwrap();
        let resolved = |incoming: Bounds| {
            let mut setup = json!({"id":"bottom","origin_model":[0.0,0.0,0.0],
                "rotation":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]],
                "stock":blank, "incoming_stock":incoming, "gripped_stock":incoming});
            resolve_in(
                &mut setup,
                &fixtures,
                Some(SetupFixture::Clamp),
                part,
                &Value::Null,
            )
            .unwrap();
            let z = |id: &str| {
                let item = setup["fixtures"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["id"] == id)
                    .unwrap()
                    .clone();
                [
                    item["min"][2].as_f64().unwrap(),
                    item["max"][2].as_f64().unwrap(),
                ]
            };
            (z("toe"), z("through"))
        };
        assert_eq!(resolved(blank), ([0., 15.], [-20., 0.]));
        assert_eq!(resolved(carried), ([-2., 13.], [-20., -2.]));
    }

    /// A clamp and a seated plate placed in model coordinates keep their
    /// place over the part but stand on the stock as it changes: a stock
    /// grown 2 mm higher lifts the clamp onto its new top, and a plate set
    /// under the stock drops with its bottom. A block on no seat stays put.
    #[test]
    fn clamps_and_plates_stand_on_the_stock_as_it_changes() {
        let fixtures = |stock_top: f64| -> Fixtures {
            serde_json::from_value(json!({"items":[
                {"id":"toe","kind":"clamp","frame":"model","center":[-30.0,0.0],"size":[20.0,20.0],
                 "zMin":stock_top,"zMax":stock_top + 15.0},
                {"id":"plate","kind":"box","frame":"model","seat":"stockBottom","center":[0.0,0.0],
                 "size":[90.0,80.0],"zMin":-25.0,"zMax":-10.0},
                {"id":"block","kind":"box","frame":"model","center":[60.0,0.0],"size":[10.0,10.0],
                 "zMin":-10.0,"zMax":-3.0},
            ]}))
            .unwrap()
        };
        let part = Bounds {
            min: [-18., -13., -10.],
            max: [18., 13., 0.],
        };
        let resolved = |stock: Bounds| {
            let mut setup = json!({"id":"top","origin_model":[0.0,0.0,0.0],
                "rotation":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]],
                "stock":stock, "incoming_stock":stock, "gripped_stock":stock});
            // Placed when the stock's top was at 0 and its bottom at -10.
            resolve_in(
                &mut setup,
                &fixtures(0.),
                Some(SetupFixture::Clamp),
                part,
                &Value::Null,
            )
            .unwrap();
            let z = |id: &str| {
                let item = setup["fixtures"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["id"] == id)
                    .unwrap()
                    .clone();
                [
                    item["min"][2].as_f64().unwrap(),
                    item["max"][2].as_f64().unwrap(),
                ]
            };
            (z("toe"), z("plate"), z("block"))
        };
        let placed = Bounds {
            min: [-35., -30., -10.],
            max: [35., 30., 0.],
        };
        assert_eq!(resolved(placed), ([0., 15.], [-25., -10.], [-10., -3.]));
        let grown = Bounds {
            min: [-35., -30., -11.],
            max: [35., 30., 2.],
        };
        assert_eq!(resolved(grown), ([2., 17.], [-26., -11.], [-10., -3.]));
    }

    #[test]
    fn plate_gap_tracks_carried_stock_in_the_remounted_work_frame() {
        // Work Z is model X, so the plate is 4 mm thick after remounting.
        let authored: Fixtures = serde_json::from_value(json!({"items":[
            {"id":"plate","kind":"box","frame":"model","seat":"stockBottom",
             "stockBottomGap":2.5,"center":[0.,4.],"size":[4.,30.],"zMin":-8.,"zMax":0.},
            {"id":"toe","kind":"clamp","center":[5.,5.],"size":[8.,8.],"height":3.}
        ]}))
        .unwrap();
        let fixtures: Fixtures =
            serde_json::from_slice(&serde_json::to_vec(&authored).unwrap()).unwrap();
        fixtures.validate().unwrap();
        let stock = Bounds {
            min: [-10.; 3],
            max: [10.; 3],
        };
        let mut setup = json!({"id":"side","origin_model":[0.,0.,0.],
            "rotation":[[0.,1.,0.],[0.,0.,1.],[1.,0.,0.]],
            "stock":stock, "incoming_stock":stock, "gripped_stock":stock});
        resolve_in(
            &mut setup,
            &fixtures,
            Some(SetupFixture::Plate),
            stock,
            &Value::Null,
        )
        .unwrap();
        assert_eq!(setup["fixtures"][0]["min"], json!([-11., -8., -16.5]));
        assert_eq!(setup["fixtures"][0]["max"], json!([19., 0., -12.5]));
        let clamp = setup["fixtures"][1].clone();
        setup["incoming_stock"]["min"][2] = json!(-7.);
        resolve_carried(&mut setup, &fixtures, Some(SetupFixture::Plate)).unwrap();
        assert_eq!(setup["fixtures"][0]["min"], json!([-11., -8., -13.5]));
        assert_eq!(setup["fixtures"][0]["max"], json!([19., 0., -9.5]));
        assert_eq!(setup["fixtures"][1], clamp);
    }

    #[test]
    fn plate_gap_requires_a_bottom_seat_and_nonnegative_distance() {
        for (kind, seat, gap) in [
            ("box", Some("stockBottom"), -0.1),
            ("clamp", Some("stockBottom"), 1.),
            ("box", Some("stockTop"), 1.),
            ("box", None, 1.),
        ] {
            let fixture: Fixtures = serde_json::from_value(json!({"items":[
                {"id":"fixture","kind":kind,"seat":seat,"stockBottomGap":gap,
                 "center":[0.,0.],"size":[10.,10.],"zMin":-5.,"zMax":0.}
            ]}))
            .unwrap();
            assert!(fixture.validate().unwrap_err().contains("gap"));
        }
    }

    #[test]
    fn fixed_parallels_follow_the_authored_jaw_axis_and_width() {
        let mut setup = json!({
            "vise":{"jawWidth":20., "axis":"Y", "underStockClearance":2.},
            "gripped_stock":{"min":[0.,0.,0.],"max":[40.,60.,16.]},
            "fixtures":[]
        });
        let drill = DrillBreakthrough {
            center: [5., 30.],
            radius: 2.,
            tip_z: -3.,
        };
        seat_vise(&mut setup, &[drill], 0.01, Some(2.)).unwrap();
        assert_eq!(setup["vise"]["underStockClearance"], 2.);
        let left = &setup["fixtures"][0];
        assert_eq!(left["min"], json!([0., 20., -2.]));
        assert_eq!(left["max"], json!([2.98, 40., 0.]));
        assert_eq!(setup["fixtures"][1]["min"], json!([34., 20., -2.]));

        setup["fixtures"] = json!([]);
        let edge = DrillBreakthrough {
            center: [1., 30.],
            radius: 2.,
            tip_z: -1.,
        };
        seat_vise(&mut setup, &[edge], 0.01, Some(2.)).unwrap();
        assert_eq!(setup["parallels"], false);
        assert_eq!(setup["fixtures"], json!([]));
    }

    /// The default vise stands its jaws on a body under the stock, so it
    /// is drawn as a vise rather than two bars; the body is drawn only.
    /// Raised on parallels for a drill, the jaws and body drop with the
    /// floor, under the drill's exit.
    #[test]
    fn the_vise_jaws_stand_on_a_body_under_the_stock() {
        let stock = Bounds {
            min: [0., 0., -20.],
            max: [100., 60., 0.],
        };
        let part = Bounds {
            min: [1., 1., -19.],
            max: [99., 59., -1.],
        };
        let mut setup = json!({"id":"top","origin_model":[0.0,0.0,0.0],
            "rotation":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]],
            "stock":stock, "incoming_stock":stock, "gripped_stock":stock});
        resolve_in(
            &mut setup,
            &Fixtures::default(),
            Some(SetupFixture::Vise),
            part,
            &Value::Null,
        )
        .unwrap();
        let z = |setup: &Value, id: &str| -> [f64; 2] {
            let item = setup["fixtures"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == id)
                .unwrap_or_else(|| panic!("{id} in {}", setup["fixtures"]));
            [
                item["min"][2].as_f64().unwrap(),
                item["max"][2].as_f64().unwrap(),
            ]
        };
        let grip = setup["vise"]["gripDepth"].as_f64().unwrap();
        assert_eq!(z(&setup, "jaw-0"), [-20., -20. + grip]);
        assert_eq!(z(&setup, "jaw-1"), [-20., -20. + grip]);
        // As deep again as the stock, across both jaws.
        assert_eq!(z(&setup, "vise-body"), [-40., -20.]);
        let body = setup["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "vise-body")
            .unwrap()
            .clone();
        assert_eq!(body["min"][1], -15.);
        assert_eq!(body["max"][1], 75.);
        assert!(drawn_only(&body));
        let drill = DrillBreakthrough {
            center: [50., 30.],
            radius: 2.5,
            tip_z: -23.,
        };
        seat_vise(&mut setup, &[drill], 0.01, None).unwrap();
        let gap = setup["vise"]["underStockClearance"].as_f64().unwrap();
        assert_eq!(gap, 4.);
        assert_eq!(z(&setup, "jaw-0"), [-24., -20. + grip]);
        assert_eq!(z(&setup, "vise-body"), [-44., -24.]);
    }
}
