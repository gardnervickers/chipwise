use chipwise_post::PostOptions;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

use crate::cutting::{DEFAULT_MACHINE, DEFAULT_MATERIAL};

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

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Stock {
    Offsets { min: [f64; 3], max: [f64; 3] },
    Size { size: [f64; 3] },
    Explicit { min: [f64; 3], max: [f64; 3] },
}

impl Stock {
    pub(crate) fn bounds(&self, part: Bounds) -> Result<Bounds, String> {
        let bounds = match self {
            Self::Offsets { min, max } => Bounds {
                min: std::array::from_fn(|i| part.min[i] - min[i]),
                max: std::array::from_fn(|i| part.max[i] + max[i]),
            },
            Self::Size { size } => {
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
        }
        .validate("stock")?;
        if (0..3).any(|i| bounds.min[i] > part.min[i] + 1e-7 || bounds.max[i] < part.max[i] - 1e-7)
        {
            return Err("stock must enclose the part".into());
        }
        Ok(bounds)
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

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginZ {
    #[default]
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Origin {
    pub reference: Reference,
    pub xy: OriginXY,
    pub z: OriginZ,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Setup {
    pub id: String,
    pub side: String,
    pub work_offset: String,
    pub origin: Origin,
    pub secondary_roughing: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            id: "top".into(),
            side: "top".into(),
            work_offset: "G54".into(),
            origin: Origin::default(),
            secondary_roughing: false,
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

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureKind {
    Clamp,
    Vise,
    Keepout,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub label: String,
    pub kind: FixtureKind,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolLibrary {
    pub tools: Vec<Value>,
    pub only_use_these: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Operation {
    pub id: String,
    pub setup: String,
    pub kind: String,
    pub enabled: bool,
    pub order: Option<u32>,
    pub overrides: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calculated: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<Value>,
}

impl Default for Operation {
    fn default() -> Self {
        Self {
            id: String::new(),
            setup: String::new(),
            kind: String::new(),
            enabled: true,
            order: None,
            overrides: Map::new(),
            calculated: None,
            geometry: None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coolant {
    #[default]
    Off,
    Flood,
    Mist,
    Air,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Job {
    pub step: StepReference,
    pub units: String,
    pub material: String,
    pub machine: String,
    pub postprocessor: String,
    pub post_options: PostOptions,
    pub stock: Stock,
    pub setups: Vec<Setup>,
    pub fixtures: Vec<Fixture>,
    pub tool_library: ToolLibrary,
    pub operations: Vec<Operation>,
    pub coolant: Coolant,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            step: StepReference::default(),
            units: "mm".into(),
            material: DEFAULT_MATERIAL.into(),
            machine: DEFAULT_MACHINE.into(),
            postprocessor: "linuxcnc".into(),
            post_options: PostOptions::default(),
            stock: Stock::default(),
            setups: Vec::new(),
            fixtures: Vec::new(),
            tool_library: ToolLibrary::default(),
            operations: Vec::new(),
            coolant: Coolant::default(),
        }
    }
}

impl Job {
    pub(crate) fn validate(&self, sha256: &str) -> Result<(), String> {
        if self.units != "mm" {
            return Err("job units must be mm".into());
        }
        if !self.step.sha256.is_empty() && self.step.sha256 != sha256 {
            return Err("job STEP SHA-256 does not match the uploaded part".into());
        }
        if self.fixtures.len() > 256 {
            return Err("at most 256 fixture boxes are supported".into());
        }
        for fixture in &self.fixtures {
            Bounds {
                min: fixture.min,
                max: fixture.max,
            }
            .validate(&fixture.label)?;
        }
        let mut sides = BTreeSet::new();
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
            if !["top", "bottom", "front", "back", "left", "right"].contains(&setup.side.as_str())
                || !sides.insert(&setup.side)
            {
                return Err(format!(
                    "setup {}: use each supported side at most once",
                    setup.id
                ));
            }
            setup.offset_number()?;
        }
        Ok(())
    }
}
