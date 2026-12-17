use chipwise_post::PostOptions;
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
    /// Which product of an assembly STEP is the part; the one with the most
    /// faces when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<usize>,
    /// Required where product definition and document coordinates differ.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<StepFrame>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepFrame {
    Document,
}

impl crate::Part {
    /// The source digest and product already identify the exact placement.
    /// Only placed products need to distinguish jobs authored in the old
    /// product-definition coordinates from jobs authored in the file frame.
    pub fn step_frame(&self) -> Option<StepFrame> {
        self.model
            .as_ref()
            .is_some_and(crate::PartModel::placed)
            .then_some(StepFrame::Document)
    }
}

impl Job {
    /// Check before resolving any saved coordinates, picks or setup axes.
    pub fn check_step_frame(&self, part: &crate::Part) -> Result<(), String> {
        if self
            .step
            .product
            .is_some_and(|product| product != crate::bodies::product(part))
        {
            return Err("Job names a different STEP product".into());
        }
        if self.step.frame != part.step_frame()
            && (self.step.frame.is_some()
                || !self.setups.is_empty()
                || !self.operations.is_empty()
                || !self.bodies.is_empty()
                || !self.fixtures.boxes().is_empty())
        {
            return Err("This job does not confirm the STEP document placement. Reopen the STEP and recreate the setups and toolpaths in the placed model.".into());
        }
        Ok(())
    }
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

/// The job's blank, in model coordinates.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Stock {
    /// The part's box grown by an amount on each of its six sides, in mm.
    #[serde(rename_all = "camelCase")]
    Relative {
        x_min: f64,
        x_max: f64,
        y_min: f64,
        y_max: f64,
        z_min: f64,
        z_max: f64,
    },
    /// A box of a given size, placed on the part along each axis.
    Fixed {
        size: [f64; 3],
        #[serde(default)]
        place: [Place; 3],
    },
    /// Total extra material along each axis, placed on the part as for Fixed.
    RelativeBox {
        extra: [f64; 3],
        #[serde(default)]
        place: [Place; 3],
    },
    /// A selected STEP solid in the part frame.
    Mesh {
        mesh: crate::bodies::BodyMesh,
        /// Authored setting to restore when the stock pick is cleared.
        authored: Box<Stock>,
    },
    /// A box at these model coordinates.
    Bounds { min: [f64; 3], max: [f64; 3] },
    /// Round bar stock coaxial with a model axis through the centre of the
    /// part's bounds.
    Round {
        axis: BarAxis,
        diameter: Size,
        /// The bar's length, or what it adds past each end of the part.
        length: Size,
        /// More bar past the part's low and high end along the axis, on top
        /// of `length`: the length a chuck holds and the jaws' clearance.
        #[serde(default, skip_serializing_if = "no_stick_out")]
        stick_out: [f64; 2],
        /// Placement along the bar axis. Older bar definitions reserve
        /// stick-out first and centre the remaining length.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Place>,
    },
}

/// Where constructed stock sits relative to the part along one axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// Centred on the part.
    #[default]
    Center,
    /// Its centre this far in the positive direction from the part centre.
    Centered(f64),
    /// Its low face this far below the part's.
    FromMin(f64),
    /// Its high face this far above the part's.
    FromMax(f64),
}

impl Place {
    fn minimum(self, part_min: f64, part_max: f64, size: f64) -> Result<f64, String> {
        Ok(match self {
            Self::Center => (part_min + part_max - size) / 2.,
            Self::Centered(d) => {
                if !d.is_finite() || d.abs() > 1e6 {
                    return Err("stock placement must be finite millimetres".into());
                }
                (part_min + part_max - size) / 2. + d
            }
            Self::FromMin(d) => part_min - millimetres(d, "stock placement")?,
            Self::FromMax(d) => part_max + millimetres(d, "stock placement")? - size,
        })
    }
}

/// A size given outright, or as what is added to the part's.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Size {
    Fixed(f64),
    Grow(f64),
}

/// The model axis a bar runs along.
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

fn no_stick_out(ends: &[f64; 2]) -> bool {
    *ends == [0.; 2]
}

fn millimetres(value: f64, what: &str) -> Result<f64, String> {
    if value.is_finite() && (0.0..=1e6).contains(&value) {
        Ok(value)
    } else {
        Err(format!("{what} must be nonnegative millimetres"))
    }
}

impl Stock {
    /// The part's box grown by `low` below and `high` above it on each axis.
    pub fn grown(low: [f64; 3], high: [f64; 3]) -> Self {
        Self::Relative {
            x_min: low[0],
            x_max: high[0],
            y_min: low[1],
            y_max: high[1],
            z_min: low[2],
            z_max: high[2],
        }
    }

    /// Resolve the job's stock blank in part coordinates.
    pub fn bounds(&self, part: Bounds) -> Result<Bounds, String> {
        let bounds = match *self {
            Self::Relative {
                x_min,
                x_max,
                y_min,
                y_max,
                z_min,
                z_max,
            } => {
                let (low, high) = ([x_min, y_min, z_min], [x_max, y_max, z_max]);
                let (mut min, mut max) = (part.min, part.max);
                for i in 0..3 {
                    min[i] -= millimetres(low[i], "stock offsets")?;
                    max[i] += millimetres(high[i], "stock offsets")?;
                }
                Bounds { min, max }
            }
            Self::Fixed { size, place } => placed_box(part, size, place)?,
            Self::RelativeBox { extra, place } => {
                let mut size = [0.; 3];
                for i in 0..3 {
                    size[i] = part.max[i] - part.min[i] + millimetres(extra[i], "stock extra")?;
                }
                placed_box(part, size, place)?
            }
            Self::Bounds { min, max } => Bounds { min, max },
            Self::Mesh { ref mesh, .. } => mesh.bounds()?,
            Self::Round { .. } => {
                let bar = self.bar(part)?.expect("a round stock has a bar blank");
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

    /// The stock with a grown bar's diameter measured on the part: the
    /// circle round the part's farthest vertex from the bar's axis, plus
    /// twice the growth. A round part in a bar of its own diameter has no
    /// growth, where the circle round its bounds would add the corners.
    /// Other stock is returned as it is.
    pub fn measured(&self, part: &crate::Part) -> Result<Self, String> {
        let &Self::Round {
            axis,
            diameter: Size::Grow(grow),
            length,
            stick_out,
            place,
        } = self
        else {
            return Ok(self.clone());
        };
        let grow = millimetres(grow, "bar stock growth")?;
        Ok(Self::Round {
            axis,
            diameter: Size::Fixed(2. * (Self::minimum_bar_diameter(part, axis) / 2. + grow)),
            length,
            stick_out,
            place,
        })
    }

    /// Diameter of the smallest coaxial bar enclosing the part's sampled mesh.
    pub fn minimum_bar_diameter(part: &crate::Part, axis: BarAxis) -> f64 {
        let along = axis.index();
        let bbox = part.bbox;
        let center: [f64; 3] = std::array::from_fn(|i| (bbox.min[i] + bbox.max[i]) / 2.);
        let positions: Vec<f64> =
            serde_json::from_value(part.mesh["positions"].clone()).unwrap_or_default();
        // Never narrower than the part's bounds across the axis.
        let mut radius = (0..3)
            .filter(|&i| i != along)
            .map(|i| (bbox.max[i] - bbox.min[i]) / 2.)
            .fold(0.0, f64::max);
        if positions.len() < 3 {
            radius = (0..3)
                .filter(|&i| i != along)
                .map(|i| ((bbox.max[i] - bbox.min[i]) / 2.).powi(2))
                .sum::<f64>()
                .sqrt();
        }
        for vertex in positions.chunks_exact(3) {
            let across = (0..3)
                .filter(|&i| i != along)
                .map(|i| (vertex[i] - center[i]).powi(2))
                .sum::<f64>()
                .sqrt();
            radius = radius.max(across);
        }
        2. * radius
    }

    /// The bar blank in part coordinates, for round stock.
    ///
    /// The bar is centred on the part's bounds across its axis. A grown
    /// diameter is the circle round the part's bounds across the axis plus
    /// twice the growth; [`Stock::measured`] replaces it with the circle
    /// round the part itself. A fixed one must at least span the part across
    /// that axis; a part with corners outside the circle is reported by the
    /// planner and the verifier. With explicit placement, available material
    /// along the axis must enclose the part and leave the required stick-out.
    pub fn bar(&self, part: Bounds) -> Result<Option<BarBlank>, String> {
        let &Self::Round {
            axis,
            diameter,
            length,
            stick_out,
            place,
        } = self
        else {
            return Ok(None);
        };
        let along = axis.index();
        let center: [f64; 3] = std::array::from_fn(|i| (part.min[i] + part.max[i]) / 2.);
        let across = (0..3)
            .filter(|&i| i != along)
            .map(|i| part.max[i] - part.min[i]);
        let diameter = match diameter {
            Size::Fixed(diameter) => {
                if !(diameter.is_finite() && diameter > 0.0 && diameter <= 1e6) {
                    return Err("bar stock needs a positive diameter in millimetres".into());
                }
                let span = across.fold(0.0, f64::max);
                if diameter + 1e-7 < span {
                    return Err(format!(
                        "a {diameter} mm bar is narrower than the part's {span:.3} mm across its axis"
                    ));
                }
                diameter
            }
            Size::Grow(grow) => {
                across.map(|v| v * v).sum::<f64>().sqrt()
                    + 2. * millimetres(grow, "bar stock growth")?
            }
        };
        let extent = part.max[along] - part.min[along];
        let stick_out = [
            millimetres(stick_out[0], "bar stick-out")?,
            millimetres(stick_out[1], "bar stick-out")?,
        ];
        if let Some(place) = place {
            let size = match length {
                Size::Fixed(size) => millimetres(size, "bar stock length")?,
                Size::Grow(ends) => extent + 2. * millimetres(ends, "bar stock end allowance")?,
            };
            let mut start = center;
            let mut end = center;
            start[along] = place.minimum(part.min[along], part.max[along], size)?;
            end[along] = start[along] + size;
            if start[along] > part.min[along] - stick_out[0] + 1e-7
                || end[along] < part.max[along] + stick_out[1] - 1e-7
            {
                return Err("bar stock placement must enclose the part and leave the required chuck stick-out".into());
            }
            return Ok(Some(BarBlank {
                start,
                end,
                radius: diameter / 2.,
            }));
        }
        let ends = match length {
            Size::Fixed(length) => {
                let needed = extent + stick_out[0] + stick_out[1];
                if !(length.is_finite() && length + 1e-7 >= needed && length <= 1e6) {
                    return Err(if needed > extent {
                        format!(
                            "a {length} mm bar is shorter than the part's {extent:.3} mm along its axis and its {:.3} mm stick-out",
                            stick_out[0] + stick_out[1]
                        )
                    } else {
                        format!(
                            "a {length} mm bar is shorter than the part's {extent:.3} mm along its axis"
                        )
                    });
                }
                (length - needed).max(0.) / 2.
            }
            Size::Grow(ends) => millimetres(ends, "bar stock end allowance")?,
        };
        let mut start = center;
        let mut end = center;
        start[along] = part.min[along] - ends - stick_out[0];
        end[along] = part.max[along] + ends + stick_out[1];
        Ok(Some(BarBlank {
            start,
            end,
            radius: diameter / 2.,
        }))
    }
}

fn placed_box(part: Bounds, size: [f64; 3], place: [Place; 3]) -> Result<Bounds, String> {
    let mut min = [0.; 3];
    for i in 0..3 {
        millimetres(size[i], "stock size")?;
        min[i] = place[i].minimum(part.min[i], part.max[i], size[i])?;
    }
    Ok(Bounds {
        min,
        max: std::array::from_fn(|i| min[i] + size[i]),
    })
}

impl Default for Stock {
    fn default() -> Self {
        Self::Relative {
            x_min: 2.,
            x_max: 2.,
            y_min: 2.,
            y_max: 2.,
            z_min: 1.,
            z_max: 1.,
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
    /// A picked face or edge whose centre sets X0 and Y0, such as a hole's
    /// wall or rim. Z0 still comes from `z`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick: Option<chipwise_ops_rotary::indexed::AxisPick>,
    /// The picked centre in model coordinates, derived from `pick` each
    /// plan; kept when the part no longer has the pick.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picked: Option<[f64; 3]>,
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
    /// Turn the part end for end on the rotary: the setup's rotary line, or
    /// the bar's axis, runs the other way, so its chuck end swaps.
    #[serde(skip_serializing_if = "is_false")]
    pub rotary_reversed: bool,
    /// The rotary chuck (and tailstock) holding this setup's part, for
    /// collision checks. Only a setup that turns on the rotary has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chuck: Option<crate::fixtures::Chuck>,
    /// Hold the part still: no rotary turns it, even round stock on a
    /// machine with one.
    #[serde(skip_serializing_if = "is_false")]
    pub three_axis: bool,
    /// Regression corpus only. A document cannot request generated operations.
    #[cfg(feature = "test-programs")]
    #[serde(skip)]
    pub fixture_program: bool,
    /// The clearance (safe) and retract heights this setup's operations
    /// use unless they set their own.
    #[serde(skip_serializing_if = "SetupHeights::is_empty")]
    pub heights: SetupHeights,
}

/// A setup's default clearance and retract heights: each a reference (stock
/// top, model top, a picked point or the work zero) plus an offset along
/// the setup's Z.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SetupHeights {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearance: Option<crate::spec::heights::Height>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retract: Option<crate::spec::heights::Height>,
}

impl SetupHeights {
    pub fn is_empty(&self) -> bool {
        self.clearance.is_none() && self.retract.is_none()
    }

    pub fn validate(&self) -> Result<(), String> {
        use crate::spec::heights::Reference;
        for (name, height) in [("clearance", &self.clearance), ("retract", &self.retract)] {
            let Some(height) = height else {
                continue;
            };
            match height.from {
                Some(Reference::StockTop | Reference::ModelTop | Reference::Origin) => {}
                Some(Reference::Selection) if height.point.is_some() => {}
                _ => {
                    return Err(format!(
                        "A setup's {name} height is measured from the stock top, the model \
                         top, a picked point or the work zero"
                    ));
                }
            }
            if !height.offset.is_finite() || height.offset.abs() > 1e6 {
                return Err(format!(
                    "A setup's {name} height offset must be finite millimetres"
                ));
            }
        }
        Ok(())
    }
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
        let x = if z[0] == 0. {
            [1., 0., 0.]
        } else {
            [0., 0., -z[0]]
        };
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
    /// X is made square to Z. A setup may be tilted to the model: the
    /// planner then holds the blank as the box round it in the setup's
    /// frame, which is larger than the blank (#195).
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
        // An axis within a millionth of a model axis runs along it exactly,
        // so picks on square faces give exact frames.
        for row in &mut rows {
            if let Some(axis) = (0..3).find(|&i| row[i].abs() > 1. - 1e-6) {
                *row = std::array::from_fn(|i| if i == axis { row[i].signum() } else { 0. });
            }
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

impl Setup {
    pub(crate) fn builds_fixture(&self) -> bool {
        #[cfg(feature = "test-programs")]
        {
            self.fixture_program
        }
        #[cfg(not(feature = "test-programs"))]
        {
            false
        }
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
            rotary_reversed: false,
            chuck: None,
            three_axis: false,
            #[cfg(feature = "test-programs")]
            fixture_program: false,
            heights: SetupHeights::default(),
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

/// Every field but `kind` may be left out; a missing or unknown kind is
/// refused, naming the valid kinds. A job file read through
/// [`crate::authoring::read_job`] may leave the kind to its command and method.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub setup: String,
    /// In-memory dispatch kind: the strategy that plans this operation.
    pub kind: crate::spec::OpKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<crate::authoring::CommandId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub order: Option<u32>,
    /// Sequence after dependency-preserving tool grouping within this setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_order: Option<u32>,
    /// Optional fixed tool direction for this operation in a rotary setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<crate::Orientation>,
    #[serde(default)]
    pub overrides: Map<String, Value>,
    /// Settings scoped to complete recognized face groups of this operation.
    #[serde(
        default,
        rename = "groupOverrides",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub group_overrides: Vec<crate::feature_groups::GroupOverride>,
    /// Copy of the tool's starting cut. Individual overrides take precedence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<crate::cutting::CutRecipe>,
    /// Deserialization compatibility for job files that saved an engine choice.
    #[doc(hidden)]
    #[serde(
        default,
        rename = "engine",
        skip_serializing,
        deserialize_with = "ignore_engine"
    )]
    pub legacy_engine: (),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<crate::OperationTargets>,
    /// Picks kept from a method change that the new method cannot use. They
    /// wait to be picked again and are never widened to automatic targets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved_targets: Option<crate::OperationTargets>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calculated: Option<Value>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub readouts: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<OperationRegion>,
    /// Cutters in order of first use by this operation's checked motions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry_frame: Option<GeometryFrame>,
}

fn enabled() -> bool {
    true
}

impl Operation {
    /// An enabled operation of `kind` with nothing else set.
    pub fn new(kind: crate::spec::OpKind) -> Self {
        Self {
            id: String::new(),
            setup: String::new(),
            kind,
            command: None,
            method: None,
            name: String::new(),
            enabled: true,
            order: None,
            planned_order: None,
            orientation: None,
            overrides: Map::new(),
            group_overrides: Vec::new(),
            recipe: None,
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
    /// The calculation's warnings the user can act on, as numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calculation_causes: Vec<chipwise_feeds::Cause>,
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
    /// Runtime machine definitions retained for lowering and replay. The
    /// standalone planner uses its configured directory when absent.
    #[serde(skip)]
    pub machine_catalog: Option<crate::MachineCatalog>,
    pub machine_overrides: MachineOverrides,
    pub tools: ToolSelection,
    pub prefs: JobPreferences,
    /// Signed stock-deviation threshold in millimetres.
    pub finish_tolerance_mm: f64,
    #[serde(skip_serializing_if = "StockAccuracy::is_normal")]
    pub stock_accuracy: StockAccuracy,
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
    /// Which of the part's solids is machined, held as stock or used as
    /// workholding; unpicked slots are generated.
    #[serde(skip_serializing_if = "crate::bodies::BodySelection::is_empty")]
    pub bodies: crate::bodies::BodySelection,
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
            machine_catalog: None,
            machine_overrides: MachineOverrides::default(),
            tools: ToolSelection::default(),
            prefs: JobPreferences::default(),
            finish_tolerance_mm: DEFAULT_FINISH_TOLERANCE_MM,
            stock_accuracy: StockAccuracy::Normal,
            postprocessor: "linuxcnc".into(),
            post_options: PostOptions::default(),
            stock: Stock::default(),
            setups: Vec::new(),
            workholding: None,
            default_setup_fixture: None,
            fixtures: Fixtures::default(),
            tool_library: ToolLibrary::default(),
            operations: Vec::new(),
            bodies: Default::default(),
            legacy_engine: (),
            accepted_problems: Vec::new(),
            coolant: Coolant::default(),
            rigid_tap: false,
        }
    }
}

pub const DEFAULT_FINISH_TOLERANCE_MM: f64 = 0.1;

/// How finely the simulation samples the stock: the grid the posted program
/// is replayed on and the volume drawn from it. Planning keeps the stock its
/// tolerance asks for, so the choice never changes a toolpath.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StockAccuracy {
    #[default]
    Normal,
    Fine,
    Finest,
    /// Maximum replay cell pitch in mm, fitted to the stock in whole cells.
    Custom(f64),
}

impl StockAccuracy {
    fn is_normal(&self) -> bool {
        *self == Self::Normal
    }

    /// Target pitch for a blank with the given default grid spacing.
    pub fn spacing_mm(self, normal: f64) -> f64 {
        match self {
            Self::Normal => normal,
            Self::Fine => normal / 1.5,
            Self::Finest => normal / 2.0,
            Self::Custom(mm) => mm,
        }
    }

    /// Cells along the longest side of the drawn stock volume.
    pub fn volume_resolution(self, cells: [usize; 3]) -> usize {
        match self {
            Self::Normal => 192,
            Self::Fine => 288,
            Self::Finest => 384,
            Self::Custom(_) => cells.into_iter().max().unwrap().clamp(32, 384),
        }
    }
}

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
        } else if self.bodies.fixture.is_some() {
            // A picked fixture body holds the part in place of a vise.
            (Workholding::None, "body")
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

    pub fn rigid_tapping(&self) -> bool {
        self.machine_overrides.rigid_tap.unwrap_or_else(|| {
            self.rigid_tap
                || self
                    .machine_definition()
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
            setup.heights.validate()?;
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
        assert_eq!(
            rows(top.flipped(2)),
            rows(SetupAxes::facing("bottom").unwrap())
        );
        let quarter = top.turned().unwrap();
        assert_eq!(rows(quarter), [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]]);
        let mut turned = top;
        for _ in 0..4 {
            turned = turned.turned().unwrap();
        }
        assert_eq!(rows(turned), rows(top));
    }

    /// A picked X that leans toward Z is squared to it; a tilted frame is
    /// kept as given and a degenerate pick is refused.
    #[test]
    fn picked_axes_are_squared_and_tilted_frames_kept() {
        let leaning = SetupAxes {
            z: SetupAxis::along([0., 0., 2.]),
            x: SetupAxis::along([0., 3., 1.]),
        };
        assert_eq!(rows(leaning), [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]]);
        let tilted = SetupAxes {
            z: SetupAxis::along([0., 1., 1.]),
            x: SetupAxis::along([1., 0., 0.]),
        };
        let [x, y, z] = rows(tilted);
        let h = 0.5f64.sqrt();
        assert_eq!(x, [1., 0., 0.]);
        assert!(
            (y[1] - h).abs() < 1e-12 && (y[2] + h).abs() < 1e-12,
            "{y:?}"
        );
        assert!(
            (z[1] - h).abs() < 1e-12 && (z[2] - h).abs() < 1e-12,
            "{z:?}"
        );
        assert_eq!(tilted.face(), None);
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

    /// A setup tilted 30 degrees about X holds the blank as the box round
    /// it in the setup's frame, and its outline plans.
    #[test]
    fn a_tilted_setup_plans_in_the_box_round_the_blank() {
        let part = crate::analyse_step(include_bytes!(
            "../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let (s, c) = chipwise_trig::sin_cos(30f64.to_radians());
        let setup = Setup {
            axes: SetupAxes {
                z: SetupAxis::along([0., -s, c]),
                x: SetupAxis::along([1., 0., 0.]),
            },
            ..Setup::default()
        };
        let mut job = Job {
            stock: Stock::grown([0.; 3], [0.; 3]),
            setups: vec![setup.clone()],
            ..Job::default()
        };
        // The automatic vise cannot hold it: its jaws would sit on the box,
        // not the stock's faces.
        let refused = crate::Planner::default()
            .outline(&part, job.clone(), &crate::engine::NextRegistry::default())
            .err()
            .unwrap();
        assert!(refused.contains("tilted"), "{refused}");
        job.workholding = Some(Workholding::None);
        let frame = crate::plan::setup_coordinates(part.bbox, &job.stock, &setup).unwrap();
        // The 30 x 12 section turned 30 degrees: 30 cos + 12 sin by 30 sin + 12 cos.
        let size: [f64; 3] = std::array::from_fn(|i| frame.stock.max[i] - frame.stock.min[i]);
        assert!((size[0] - 40.).abs() < 1e-9);
        assert!((size[1] - (30. * c + 12. * s)).abs() < 1e-9, "{size:?}");
        assert!((size[2] - (30. * s + 12. * c)).abs() < 1e-9, "{size:?}");
        let planned = crate::Planner::default()
            .outline(&part, job, &crate::engine::NextRegistry::default())
            .unwrap();
        let rotation = &planned.plan["setups"][0]["rotation"];
        assert!(
            (rotation[2][2].as_f64().unwrap() - c).abs() < 1e-12,
            "{rotation}"
        );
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
