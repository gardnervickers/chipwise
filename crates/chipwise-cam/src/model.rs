use chipwise_post::{PostOptions, WorkOffset};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

use crate::cutting::{DEFAULT_MACHINE, DEFAULT_MATERIAL};
use crate::fixtures::Fixtures;
use crate::settings::{JobPreferences, MachineOverrides, ToolSelection};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StepReference {
    pub filename: String,
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    pub(crate) fn validate(self, label: &str) -> Result<Self, String> {
        if (0..3).any(|i| {
            !self.min[i].is_finite()
                || !self.max[i].is_finite()
                || self.max[i] - self.min[i] <= 0.0001
                || self.min[i].abs() > 1e6
                || self.max[i].abs() > 1e6
        }) {
            return Err(format!(
                "{label} needs finite ordered XYZ bounds in millimetres"
            ));
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SideOffsets {
    pub min_x: Option<f64>,
    pub max_x: Option<f64>,
    pub min_y: Option<f64>,
    pub max_y: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(into = "StockShape")]
pub enum Stock {
    Offsets {
        min: [f64; 3],
        max: [f64; 3],
    },
    Size {
        size: [f64; 3],
    },
    Explicit {
        min: [f64; 3],
        max: [f64; 3],
    },
    Offset {
        sides: f64,
        top: f64,
        bottom: f64,
        per_side: SideOffsets,
    },
    Box {
        size: [f64; 3],
    },
    /// Round bar stock coaxial with a part-frame axis through the centre of
    /// the part's bounds.
    Bar {
        axis: BarAxis,
        /// Bar diameter in millimetres. It must enclose the part, which the
        /// part's bounds alone cannot prove, so it is never inferred.
        diameter: f64,
        /// Extra length beyond the part at each end, in millimetres.
        ends: f64,
    },
}

/// The part-frame axis a bar runs along.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BarAxis {
    #[default]
    X,
    Y,
    Z,
}

impl BarAxis {
    pub const fn index(self) -> usize {
        match self {
            Self::X => 0,
            Self::Y => 1,
            Self::Z => 2,
        }
    }
}

/// A bar blank in some frame: the centres of its end faces and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarBlank {
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub radius: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum StockShape {
    Offsets {
        min: [f64; 3],
        max: [f64; 3],
    },
    Size {
        size: [f64; 3],
    },
    Explicit {
        min: [f64; 3],
        max: [f64; 3],
    },
    Offset {
        sides: f64,
        top: f64,
        #[serde(default)]
        bottom: f64,
        #[serde(default, rename = "perSide")]
        per_side: SideOffsets,
    },
    Box {
        size: [f64; 3],
    },
    Bar {
        axis: BarAxis,
        diameter: f64,
        #[serde(default)]
        ends: f64,
    },
}

impl From<Stock> for StockShape {
    fn from(stock: Stock) -> Self {
        match stock {
            Stock::Offsets { min, max } => Self::Offsets { min, max },
            Stock::Size { size } => Self::Size { size },
            Stock::Explicit { min, max } => Self::Explicit { min, max },
            Stock::Offset {
                sides,
                top,
                bottom,
                per_side,
            } => Self::Offset {
                sides,
                top,
                bottom,
                per_side,
            },
            Stock::Box { size } => Self::Box { size },
            Stock::Bar {
                axis,
                diameter,
                ends,
            } => Self::Bar {
                axis,
                diameter,
                ends,
            },
        }
    }
}

impl<'de> Deserialize<'de> for Stock {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = Map::<String, Value>::deserialize(deserializer)?;
        if let Some(mode) = value.remove("mode") {
            if value.insert("kind".into(), mode).is_some() {
                return Err(serde::de::Error::custom(
                    "stock accepts one of mode or kind",
                ));
            }
        }
        let shape: StockShape =
            serde_json::from_value(Value::Object(value)).map_err(serde::de::Error::custom)?;
        Ok(match shape {
            StockShape::Offsets { min, max } => Self::Offsets { min, max },
            StockShape::Size { size } => Self::Size { size },
            StockShape::Explicit { min, max } => Self::Explicit { min, max },
            StockShape::Offset {
                sides,
                top,
                bottom,
                per_side,
            } => Self::Offset {
                sides,
                top,
                bottom,
                per_side,
            },
            StockShape::Box { size } => Self::Box { size },
            StockShape::Bar {
                axis,
                diameter,
                ends,
            } => Self::Bar {
                axis,
                diameter,
                ends,
            },
        })
    }
}

impl Stock {
    /// Resolve the job's stock blank in part coordinates.
    pub fn bounds(&self, part: Bounds) -> Result<Bounds, String> {
        let bounds = match self {
            Self::Offsets { min, max } => Bounds {
                min: std::array::from_fn(|i| part.min[i] - min[i]),
                max: std::array::from_fn(|i| part.max[i] + max[i]),
            },
            Self::Offset {
                sides,
                top,
                bottom,
                per_side,
            } => {
                return Self::Offsets {
                    min: [
                        per_side.min_x.unwrap_or(*sides),
                        per_side.min_y.unwrap_or(*sides),
                        *bottom,
                    ],
                    max: [
                        per_side.max_x.unwrap_or(*sides),
                        per_side.max_y.unwrap_or(*sides),
                        *top,
                    ],
                }
                .bounds(part);
            }
            Self::Size { size } | Self::Box { size } => {
                let center = std::array::from_fn::<_, 3, _>(|i| (part.min[i] + part.max[i]) / 2.);
                Bounds {
                    min: std::array::from_fn(|i| center[i] - size[i] / 2.),
                    max: std::array::from_fn(|i| center[i] + size[i] / 2.),
                }
            }
            Self::Explicit { min, max } => Bounds {
                min: *min,
                max: *max,
            },
            Self::Bar { .. } => {
                let bar = self.bar(part)?.expect("a bar stock has a bar blank");
                let along = (0..3)
                    .find(|&i| bar.start[i] != bar.end[i])
                    .unwrap_or_default();
                Bounds {
                    min: std::array::from_fn(|i| {
                        if i == along {
                            bar.start[i].min(bar.end[i])
                        } else {
                            bar.start[i] - bar.radius
                        }
                    }),
                    max: std::array::from_fn(|i| {
                        if i == along {
                            bar.start[i].max(bar.end[i])
                        } else {
                            bar.start[i] + bar.radius
                        }
                    }),
                }
            }
        }
        .validate("stock")?;
        if (0..3).any(|i| bounds.min[i] > part.min[i] + 1e-7 || bounds.max[i] < part.max[i] - 1e-7)
        {
            return Err("stock must enclose the part".into());
        }
        Ok(bounds)
    }
}

impl Stock {
    /// The bar blank in part coordinates, for bar stock.
    ///
    /// The bar is centred on the part's bounds across its axis. Its diameter
    /// must at least span the part across that axis; a part with corners
    /// outside the circle is reported by the planner and the verifier.
    pub fn bar(&self, part: Bounds) -> Result<Option<BarBlank>, String> {
        let &Self::Bar {
            axis,
            diameter,
            ends,
        } = self
        else {
            return Ok(None);
        };
        if !(diameter.is_finite() && diameter > 0.0 && diameter <= 1e6) {
            return Err("bar stock needs a positive diameter in millimetres".into());
        }
        if !(ends.is_finite() && (0.0..=1e6).contains(&ends)) {
            return Err("bar stock end allowance must be nonnegative millimetres".into());
        }
        let along = axis.index();
        let center: [f64; 3] = std::array::from_fn(|i| (part.min[i] + part.max[i]) / 2.);
        let span = (0..3)
            .filter(|&i| i != along)
            .map(|i| part.max[i] - part.min[i])
            .fold(0.0, f64::max);
        if diameter + 1e-7 < span {
            return Err(format!(
                "a {diameter} mm bar is narrower than the part's {span:.3} mm across its axis"
            ));
        }
        let mut start = center;
        let mut end = center;
        start[along] = part.min[along] - ends;
        end[along] = part.max[along] + ends;
        Ok(Some(BarBlank {
            start,
            end,
            radius: diameter / 2.,
        }))
    }
}

impl Default for Stock {
    fn default() -> Self {
        Self::Offsets {
            min: [2., 2., 1.],
            max: [2., 2., 1.],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reference {
    Part,
    #[default]
    Stock,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginXY {
    Center,
    #[default]
    MinMin,
    MaxMin,
    MinMax,
    MaxMax,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OriginZ {
    #[default]
    Top,
    Bottom,
    #[serde(rename = "stockTop")]
    StockTop,
    #[serde(rename = "partTop")]
    PartTop,
    Custom,
    /// Halfway between the referenced box's top and bottom.
    Center,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OriginAxis {
    Min,
    Center,
    Max,
}

impl OriginAxis {
    pub(crate) fn pick(self, low: f64, high: f64) -> f64 {
        match self {
            Self::Min => low,
            Self::Center => (low + high) / 2.,
            Self::Max => high,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Origin {
    pub reference: Reference,
    pub xy: OriginXY,
    pub z: OriginZ,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<OriginAxis>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<OriginAxis>,
    /// Position of the work origin in the STEP model's coordinate system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<[f64; 3]>,
    /// Shift of the zero from the point chosen above, along the setup's axes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 3]>,
}

impl Origin {
    pub(crate) fn validate(self) -> Result<(), String> {
        if self.z == OriginZ::Custom && self.custom.is_none() {
            return Err("custom origin needs model XYZ coordinates".into());
        }
        if self
            .custom
            .is_some_and(|p| p.iter().any(|v| !v.is_finite() || v.abs() > 1e6))
        {
            return Err(
                "custom origin needs finite model XYZ coordinates within ±1000000 mm".into(),
            );
        }
        if self
            .offset
            .is_some_and(|p| p.iter().any(|v| !v.is_finite() || v.abs() > 1e6))
        {
            return Err("origin shift needs finite X, Y and Z within ±1000000 mm".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Setup {
    pub id: String,
    /// How the part is held: the setup's X and Z axes in the model.
    pub axes: SetupAxes,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture: Option<SetupFixture>,
    /// Empty until the planner assigns this setup an available work offset.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub work_offset: String,
    pub origin: Origin,
    pub secondary_roughing: bool,
    /// This setup's own vise, when it is held in one. Absent means the
    /// default jaws sized to the setup's stock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vise: Option<crate::fixtures::Vise>,
    /// How far, in mm, every tool must stay from this setup's fixtures. The
    /// replay holds posted programs to it; absent means touching is the
    /// limit (#154).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture_clearance: Option<f64>,
    /// The part's line that turns on the machine's table rotary. The work
    /// zero is placed on it; only its position along the line is chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotary_axis: Option<RotaryLine>,
}

/// How a setup holds the part: the machine's X and Z axes as directions in
/// the model. Y is Z × X, so the frame is right-handed; the tool comes down
/// along -Z. Each axis keeps the pick it came from, so it can be derived
/// again when the part changes.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetupAxes {
    pub z: SetupAxis,
    pub x: SetupAxis,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetupAxis {
    pub direction: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<chipwise_ops_rotary::indexed::AxisPick>,
}

impl SetupAxis {
    pub const fn along(direction: [f64; 3]) -> Self {
        Self {
            direction,
            from: None,
        }
    }
}

/// Which way up the part's faces point, by the model axis a setup's Z runs
/// along: the part's top faces the tool when Z is the model's +Z.
const FACES: [(&str, [f64; 3]); 6] = [
    ("top", [0., 0., 1.]),
    ("bottom", [0., 0., -1.]),
    ("front", [0., -1., 0.]),
    ("back", [0., 1., 0.]),
    ("left", [-1., 0., 0.]),
    ("right", [1., 0., 0.]),
];

impl Default for SetupAxes {
    fn default() -> Self {
        Self::facing("top").expect("top is a face")
    }
}

impl SetupAxes {
    /// The axes with the named part face toward the tool. X runs along the
    /// model's +X, or for the left and right faces along its +Z and -Z.
    pub fn facing(face: &str) -> Option<Self> {
        let &(_, z) = FACES.iter().find(|(name, _)| *name == face)?;
        let x = if z[0] == 0. { [1., 0., 0.] } else { [0., 0., -z[0]] };
        Some(Self {
            z: SetupAxis::along(z),
            x: SetupAxis::along(x),
        })
    }

    /// The part face toward the tool, when Z runs along a model axis.
    pub fn face(&self) -> Option<&'static str> {
        let z = self.rows().ok()?[2];
        FACES
            .iter()
            .find(|(_, direction)| (0..3).all(|i| (direction[i] - z[i]).abs() < 1e-9))
            .map(|(name, _)| *name)
    }

    /// The setup's X, Y and Z in model coordinates, as rotation rows that
    /// take a model direction into the setup.
    ///
    /// X is made square to Z. Only frames whose axes run along the model's
    /// axes are supported: the planner's stock and part boxes are boxes in
    /// both frames.
    pub fn rows(&self) -> Result<[[f64; 3]; 3], String> {
        let unit = |v: [f64; 3], name: &str| {
            let n = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            if !(n.is_finite() && n > 1e-9) {
                return Err(format!("The setup's {name} axis has no direction"));
            }
            Ok(v.map(|c| c / n))
        };
        let z = unit(self.z.direction, "Z")?;
        let along = (0..3).map(|i| self.x.direction[i] * z[i]).sum::<f64>();
        let x = unit(
            std::array::from_fn(|i| self.x.direction[i] - along * z[i]),
            "X",
        )
        .map_err(|_| "The setup's X axis cannot run along its Z axis".to_string())?;
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        let mut rows = [x, y, z];
        for row in &mut rows {
            let Some(axis) = (0..3).find(|&i| row[i].abs() > 1. - 1e-6) else {
                return Err("Tilted setups are not supported yet: pick a face or edge that \
                    runs along the model's X, Y or Z, or tilt the operation instead"
                    .into());
            };
            *row = std::array::from_fn(|i| if i == axis { row[i].signum() } else { 0. });
        }
        Ok(rows)
    }

    /// The axes with one axis reversed. Reversing X or Y turns the frame
    /// about Z; reversing Z turns it about X, so the frame stays right-handed.
    pub fn flipped(self, axis: usize) -> Self {
        let negate = |a: SetupAxis| SetupAxis {
            direction: a.direction.map(|v| -v),
            from: a.from,
        };
        match axis {
            2 => Self {
                z: negate(self.z),
                x: self.x,
            },
            _ => Self {
                z: self.z,
                x: negate(self.x),
            },
        }
    }

    /// The axes turned a quarter turn about Z, X going to where Y was.
    pub fn turned(self) -> Result<Self, String> {
        let [_, y, _] = self.rows()?;
        Ok(Self {
            z: self.z,
            x: SetupAxis::along(y),
        })
    }
}

/// A line in STEP model coordinates. A saved line is read through
/// [`RotaryLine::new`], so its direction is always a unit vector.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields, try_from = "SavedRotaryLine")]
pub struct RotaryLine {
    pub point: [f64; 3],
    /// Unit direction.
    pub direction: [f64; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedRotaryLine {
    point: [f64; 3],
    direction: [f64; 3],
}

impl TryFrom<SavedRotaryLine> for RotaryLine {
    type Error = String;

    fn try_from(saved: SavedRotaryLine) -> Result<Self, String> {
        Self::new(saved.point, saved.direction)
    }
}

impl RotaryLine {
    /// A line through a point with a nonzero direction, normalized.
    pub fn new(point: [f64; 3], direction: [f64; 3]) -> Result<Self, String> {
        let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
        if !(point.iter().all(|v| v.is_finite()) && length.is_finite() && length > 1e-9) {
            return Err("A rotary axis needs a finite point and a nonzero direction".into());
        }
        Ok(Self {
            point,
            direction: direction.map(|v| v / length),
        })
    }

    /// The point on the line nearest to `p`.
    pub fn nearest(&self, p: [f64; 3]) -> [f64; 3] {
        let t: f64 = (0..3)
            .map(|i| (p[i] - self.point[i]) * self.direction[i])
            .sum();
        std::array::from_fn(|i| self.point[i] + t * self.direction[i])
    }
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            id: "top".into(),
            axes: SetupAxes::default(),
            fixture: None,
            work_offset: String::new(),
            origin: Origin::default(),
            secondary_roughing: false,
            vise: None,
            fixture_clearance: None,
            rotary_axis: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupFixture {
    Vise,
    Clamp,
    Plate,
    None,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Workholding {
    None,
    #[default]
    Vise,
    Clamps,
    Plate,
}

impl From<SetupFixture> for Workholding {
    fn from(fixture: SetupFixture) -> Self {
        match fixture {
            SetupFixture::None => Self::None,
            SetupFixture::Vise => Self::Vise,
            SetupFixture::Clamp => Self::Clamps,
            SetupFixture::Plate => Self::Plate,
        }
    }
}

impl From<Workholding> for SetupFixture {
    fn from(workholding: Workholding) -> Self {
        match workholding {
            Workholding::None => Self::None,
            Workholding::Vise => Self::Vise,
            Workholding::Clamps => Self::Clamp,
            Workholding::Plate => Self::Plate,
        }
    }
}

impl Setup {
    pub(crate) fn offset_number(&self) -> Result<u8, String> {
        [
            "G54", "G55", "G56", "G57", "G58", "G59", "G59.1", "G59.2", "G59.3",
        ]
        .iter()
        .position(|offset| *offset == self.work_offset)
        .map(|index| index as u8 + 1)
        .ok_or_else(|| format!("setup {}: work_offset must be G54 through G59.3", self.id))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolLibrary {
    pub tools: Vec<Value>,
    pub only_use_these: bool,
}

/// Work frame in which a saved, user-authored geometry record was entered.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryFrame {
    /// The setup's rotation rows ([`SetupAxes::rows`]).
    pub rotation: [[f64; 3]; 3],
    pub origin_model: [f64; 3],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Operation {
    pub id: String,
    pub setup: String,
    /// In-memory dispatch name. Job files from schema version 2 also carry
    /// the authored command and method, from which it can be derived.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<crate::authoring::CommandId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    pub name: String,
    pub enabled: bool,
    pub order: Option<u32>,
    /// Sequence after dependency-preserving tool grouping within this setup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_order: Option<u32>,
    /// Optional fixed tool direction for this operation in a rotary setup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orientation: Option<crate::Orientation>,
    pub overrides: Map<String, Value>,
    /// Deserialization compatibility for job files that saved an engine choice.
    #[doc(hidden)]
    #[serde(
        rename = "engine",
        skip_serializing,
        deserialize_with = "ignore_engine"
    )]
    pub legacy_engine: (),
    #[serde(skip_serializing_if = "Option::is_none")]
    pub targets: Option<crate::OperationTargets>,
    /// Picks kept from a method change that the new method cannot use. They
    /// wait to be picked again and are never widened to automatic targets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved_targets: Option<crate::OperationTargets>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calculated: Option<Value>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub readouts: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<OperationRegion>,
    /// Cutters in order of first use by this operation's checked motions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry_frame: Option<GeometryFrame>,
}

impl Default for Operation {
    fn default() -> Self {
        Self {
            id: String::new(),
            setup: String::new(),
            kind: String::new(),
            command: None,
            method: None,
            name: String::new(),
            enabled: true,
            order: None,
            planned_order: None,
            orientation: None,
            overrides: Map::new(),
            legacy_engine: (),
            targets: None,
            unresolved_targets: None,
            calculated: None,
            params: Value::Null,
            readouts: Value::Null,
            status: None,
            reason: None,
            regions: Vec::new(),
            tool_ids: Vec::new(),
            geometry: None,
            geometry_frame: None,
        }
    }
}

/// Readback of each machining region within a grouped operation.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OperationRegion {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spindle_rpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feed_mm_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plunge_mm_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calculation_notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restricted_chamfer_edges: Vec<String>,
    pub params: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coolant {
    #[default]
    Auto,
    Off,
    Flood,
    Mist,
    Air,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Job {
    /// Read as 1 when absent. Always written as the current version.
    #[serde(
        default = "crate::authoring::legacy_schema_version",
        serialize_with = "crate::authoring::serialize_schema_version",
        deserialize_with = "crate::authoring::deserialize_schema_version"
    )]
    pub schema_version: u32,
    pub step: StepReference,
    pub units: String,
    pub material: String,
    pub machine: String,
    pub machine_overrides: MachineOverrides,
    pub tools: ToolSelection,
    pub prefs: JobPreferences,
    /// Signed stock-deviation threshold in millimetres.
    pub finish_tolerance_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wcs: Option<WorkOffset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    pub postprocessor: String,
    pub post_options: PostOptions,
    pub stock: Stock,
    pub setups: Vec<Setup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workholding: Option<Workholding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_setup_fixture: Option<SetupFixture>,
    pub fixtures: Fixtures,
    pub tool_library: ToolLibrary,
    pub operations: Vec<Operation>,
    /// Deserialization compatibility for job files that saved an engine choice.
    #[doc(hidden)]
    #[serde(
        rename = "engine",
        skip_serializing,
        deserialize_with = "ignore_engine"
    )]
    pub legacy_engine: (),
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_problems: Vec<String>,
    pub coolant: Coolant,
    #[serde(
        rename = "rigidTap",
        alias = "rigid_tap",
        skip_serializing_if = "is_false"
    )]
    pub rigid_tap: bool,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            schema_version: crate::authoring::SCHEMA_VERSION,
            step: StepReference::default(),
            units: "mm".into(),
            material: DEFAULT_MATERIAL.into(),
            machine: DEFAULT_MACHINE.into(),
            machine_overrides: MachineOverrides::default(),
            tools: ToolSelection::default(),
            prefs: JobPreferences::default(),
            finish_tolerance_mm: DEFAULT_FINISH_TOLERANCE_MM,
            wcs: None,
            origin: None,
            postprocessor: "linuxcnc".into(),
            post_options: PostOptions::default(),
            stock: Stock::default(),
            setups: Vec::new(),
            workholding: None,
            default_setup_fixture: None,
            fixtures: Fixtures::default(),
            tool_library: ToolLibrary::default(),
            operations: Vec::new(),
            legacy_engine: (),
            accepted_problems: Vec::new(),
            coolant: Coolant::default(),
            rigid_tap: false,
        }
    }
}

pub const DEFAULT_FINISH_TOLERANCE_MM: f64 = 0.1;

fn ignore_engine<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(deserializer).map(|_| ())
}

fn is_false(value: &bool) -> bool {
    !value
}

impl Job {
    pub fn effective_workholding(&self, setup: Option<&Setup>) -> Workholding {
        self.workholding_setting(setup).0
    }

    /// Resolve the selected workholding and identify where the choice came from.
    pub fn workholding_setting(&self, setup: Option<&Setup>) -> (Workholding, &'static str) {
        if let Some(fixture) = setup.and_then(|setup| setup.fixture) {
            (fixture.into(), "setup")
        } else if let Some(workholding) = self.workholding {
            (workholding, "job")
        } else if let Some(fixture) = self.default_setup_fixture {
            (fixture.into(), "job")
        } else if setup.is_some_and(|setup| setup.vise.is_some()) {
            (Workholding::Vise, "setup")
        } else if let Some(workholding) = self
            .fixtures
            .authored_workholding(setup.map(|setup| setup.id.as_str()))
        {
            (workholding, "job")
        } else {
            (Workholding::default(), "auto")
        }
    }

    pub(crate) fn rigid_tapping(&self) -> bool {
        self.machine_overrides.rigid_tap.unwrap_or_else(|| {
            self.rigid_tap
                || crate::catalogs::machine_profile(&self.machine)
                    .is_ok_and(|machine| machine.rigid_tapping)
        })
    }

    pub(crate) fn validate(&self, sha256: &str) -> Result<(), String> {
        self.prefs.validate()?;
        if !(1e-7..=1.).contains(&self.finish_tolerance_mm) {
            return Err("finish tolerance must be between 0.0000001 and 1 mm".into());
        }
        if self.units != "mm" {
            return Err("job units must be mm".into());
        }
        if !self.step.sha256.is_empty() && self.step.sha256 != sha256 {
            return Err("job STEP SHA-256 does not match the uploaded part".into());
        }
        self.fixtures.validate()?;
        if let Some(origin) = self.origin {
            origin.validate()?;
        }
        let mut ids = BTreeSet::new();
        for setup in &self.setups {
            if setup.id.is_empty()
                || setup.id.len() > 48
                || !setup
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || !ids.insert(&setup.id)
            {
                return Err(
                    "setup IDs must be unique and use 1–48 letters, digits, hyphens or underscores"
                        .into(),
                );
            }
            setup
                .axes
                .rows()
                .map_err(|error| format!("setup {}: {error}", setup.id))?;
            if !setup.work_offset.is_empty() {
                setup.offset_number()?;
            }
            setup.origin.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod rotary_line_tests {
    use super::*;

    /// A saved rotary axis is read through the checked constructor (#123).
    #[test]
    fn a_saved_rotary_axis_is_normalized_or_refused() {
        let line: RotaryLine =
            serde_json::from_str(r#"{"point":[1,2,3],"direction":[0,0,2]}"#).unwrap();
        assert_eq!(line.direction, [0.0, 0.0, 1.0]);
        assert_eq!(line.nearest([5.0, 5.0, 7.0]), [1.0, 2.0, 7.0]);
        for bad in [
            r#"{"point":[1,2,3],"direction":[0,0,0]}"#,
            r#"{"point":[1,2,3],"direction":[0,0,1],"extra":1}"#,
        ] {
            assert!(serde_json::from_str::<RotaryLine>(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod setup_axes_tests {
    use super::*;

    fn rows(axes: SetupAxes) -> [[f64; 3]; 3] {
        axes.rows().unwrap()
    }

    /// Each part face gives the rotation the six fixed setups used.
    #[test]
    fn each_face_turns_the_part_as_the_six_standard_setups() {
        let expected = [
            ("top", [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]),
            ("bottom", [[1., 0., 0.], [0., -1., 0.], [0., 0., -1.]]),
            ("front", [[1., 0., 0.], [0., 0., 1.], [0., -1., 0.]]),
            ("back", [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]]),
            ("left", [[0., 0., 1.], [0., 1., 0.], [-1., 0., 0.]]),
            ("right", [[0., 0., -1.], [0., 1., 0.], [1., 0., 0.]]),
        ];
        for (face, want) in expected {
            let axes = SetupAxes::facing(face).unwrap();
            assert_eq!(rows(axes), want, "{face}");
            assert_eq!(axes.face(), Some(face));
        }
        assert!(SetupAxes::facing("upside").is_none());
    }

    /// Flipping keeps the frame right-handed; four quarter turns come back.
    #[test]
    fn flips_and_turns_keep_a_right_handed_frame() {
        let top = SetupAxes::default();
        assert_eq!(
            rows(top.flipped(0)),
            [[-1., 0., 0.], [0., -1., 0.], [0., 0., 1.]]
        );
        assert_eq!(rows(top.flipped(1)), rows(top.flipped(0)));
        assert_eq!(rows(top.flipped(2)), rows(SetupAxes::facing("bottom").unwrap()));
        let quarter = top.turned().unwrap();
        assert_eq!(rows(quarter), [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]]);
        let mut turned = top;
        for _ in 0..4 {
            turned = turned.turned().unwrap();
        }
        assert_eq!(rows(turned), rows(top));
    }

    /// A picked X that leans toward Z is squared to it; a tilted or
    /// degenerate pick is refused.
    #[test]
    fn picked_axes_are_squared_and_tilted_frames_refused() {
        let leaning = SetupAxes {
            z: SetupAxis::along([0., 0., 2.]),
            x: SetupAxis::along([0., 3., 1.]),
        };
        assert_eq!(rows(leaning), [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]]);
        let tilted = SetupAxes {
            z: SetupAxis::along([0., 1., 1.]),
            x: SetupAxis::along([1., 0., 0.]),
        };
        assert!(tilted.rows().unwrap_err().contains("Tilted setups"));
        let parallel = SetupAxes {
            z: SetupAxis::along([0., 0., 1.]),
            x: SetupAxis::along([0., 0., -4.]),
        };
        assert!(parallel.rows().unwrap_err().contains("cannot run along"));
        let empty = SetupAxes {
            z: SetupAxis::along([0., 0., 0.]),
            x: SetupAxis::along([1., 0., 0.]),
        };
        assert!(empty.rows().is_err());
    }

    /// Two setups may hold the part the same way up; their IDs must differ.
    #[test]
    fn two_setups_may_face_the_same_way() {
        let mut job = Job::default();
        let top = Setup::default();
        let turned = Setup {
            id: "top-2".into(),
            axes: top.axes.turned().unwrap(),
            ..Setup::default()
        };
        job.setups = vec![top.clone(), turned];
        job.validate("").unwrap();
        job.setups.push(top);
        assert!(job.validate("").is_err());
    }
}
