//! Fusion-style operation heights: clearance, retract, feed, top and bottom,
//! each measured from a reference plus a signed offset.
//!
//! Every level is a signed position along the operation's own tool axis,
//! in the same chart the planners use for `clearance_z_mm` and
//! `floor_z_mm`. Stock and model references come from the operation-local
//! setup, so a flipped or indexed setup measures "up" along its own axis.
//! A positive offset always moves the level away from the part along that
//! axis. Unset heights follow the strategy's reference or motion rule.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

mod defaults;
pub use defaults::RoughingDepth;
pub(crate) use defaults::apply_operation;

use super::OpKind;
use super::{Setting, StrategySpec, settings};

/// Workbench and native key for the heights object.
pub const KEY: &str = "heights";

/// Exact blank levels when the indexed stock box is only an enclosure.
pub(crate) const STOCK_LEVELS: &str = "stock_height_levels";

/// Default offsets used when a set height refers to an unset one. They
/// match Fusion's defaults so a copied setup resolves the same way.
const DEFAULT_RETRACT_ABOVE_STOCK: f64 = 5.0;
const DEFAULT_CLEARANCE_ABOVE_RETRACT: f64 = 5.0;
const DEFAULT_FEED_ABOVE_TOP: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reference {
    Clearance,
    Retract,
    Feed,
    Top,
    Bottom,
    StockTop,
    StockBottom,
    /// Midplane of the original blank along the operation axis.
    StockCenter,
    ModelTop,
    ModelBottom,
    /// The level of a selected guide or a wall band's lower boundary.
    Contour,
    /// The lowest selected floor in this machining scope.
    SelectedFloor,
    /// A picked model point, projected onto the operation axis.
    Selection,
    /// The operation's work origin: the offset is an absolute level.
    Origin,
    /// Per-hole mouth, for hole operations.
    HoleTop,
    /// Per-hole bottom, for hole operations.
    HoleBottom,
    /// Feed height only: rapid down to the automatic entry level.
    Disabled,
    /// Bottom height of a pointed drill: cut a chamfer of this width.
    ChamferWidth,
    /// Bottom height of a pointed drill: cut a countersink of this diameter.
    ChamferDiameter,
}

impl Reference {
    pub const ALL: &'static [Self] = &[
        Self::Clearance,
        Self::Retract,
        Self::Feed,
        Self::Top,
        Self::Bottom,
        Self::StockTop,
        Self::StockBottom,
        Self::StockCenter,
        Self::ModelTop,
        Self::ModelBottom,
        Self::Contour,
        Self::SelectedFloor,
        Self::Selection,
        Self::Origin,
        Self::HoleTop,
        Self::HoleBottom,
        Self::Disabled,
        Self::ChamferWidth,
        Self::ChamferDiameter,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clearance => "clearance",
            Self::Retract => "retract",
            Self::Feed => "feed",
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::StockTop => "stockTop",
            Self::StockBottom => "stockBottom",
            Self::StockCenter => "stockCenter",
            Self::ModelTop => "modelTop",
            Self::ModelBottom => "modelBottom",
            Self::Contour => "contour",
            Self::SelectedFloor => "selectedFloor",
            Self::Selection => "selection",
            Self::Origin => "origin",
            Self::HoleTop => "holeTop",
            Self::HoleBottom => "holeBottom",
            Self::Disabled => "disabled",
            Self::ChamferWidth => "chamferWidth",
            Self::ChamferDiameter => "chamferDiameter",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Clearance => "Clearance height",
            Self::Retract => "Retract height",
            Self::Feed => "Feed height",
            Self::Top => "Top height",
            Self::Bottom => "Bottom height",
            Self::StockTop => "Stock top",
            Self::StockBottom => "Stock bottom",
            Self::StockCenter => "Stock center",
            Self::ModelTop => "Model top",
            Self::ModelBottom => "Model bottom",
            Self::Contour => "Selected contour(s)",
            Self::SelectedFloor => "Selected floor",
            Self::Selection => "Selection",
            Self::Origin => "Origin (absolute)",
            Self::HoleTop => "Hole top",
            Self::HoleBottom => "Hole bottom",
            Self::Disabled => "Disabled",
            Self::ChamferWidth => "To chamfer width",
            Self::ChamferDiameter => "To chamfer diameter",
        }
    }

    fn slot(self) -> Option<Slot> {
        Some(match self {
            Self::Clearance => Slot::Clearance,
            Self::Retract => Slot::Retract,
            Self::Feed => Slot::Feed,
            Self::Top => Slot::Top,
            Self::Bottom => Slot::Bottom,
            _ => return None,
        })
    }
}

/// The five heights, in Fusion's top-to-bottom order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Clearance,
    Retract,
    Feed,
    Top,
    Bottom,
}

impl Slot {
    pub const ALL: [Self; 5] = [
        Self::Clearance,
        Self::Retract,
        Self::Feed,
        Self::Top,
        Self::Bottom,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clearance => "clearance",
            Self::Retract => "retract",
            Self::Feed => "feed",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Clearance => "Clearance height",
            Self::Retract => "Retract height",
            Self::Feed => "Feed height",
            Self::Top => "Top height",
            Self::Bottom => "Bottom height",
        }
    }

    const fn index(self) -> usize {
        self as usize
    }

    /// References each height may use, as offered in the settings pane.
    pub fn references(self, support: HeightSupport) -> Vec<Reference> {
        use Reference::*;
        let mut refs: Vec<_> = Slot::ALL
            .into_iter()
            .filter(|other| *other != self && support.allows(*other))
            .filter_map(|other| {
                Reference::ALL
                    .iter()
                    .copied()
                    .find(|r| r.slot() == Some(other))
            })
            .collect();
        refs.extend([StockTop, StockBottom]);
        if support != HeightSupport::TURNING {
            refs.push(StockCenter);
        }
        refs.extend([ModelTop, ModelBottom, Selection]);
        refs.push(Origin);
        if support.contour {
            refs.push(Contour);
        }
        if support.selected_floor {
            refs.push(SelectedFloor);
        }
        if support.holes && matches!(self, Slot::Retract | Slot::Bottom) {
            refs.push(HoleTop);
            if self == Slot::Bottom {
                refs.push(HoleBottom);
            }
        }
        if self == Slot::Feed {
            refs.insert(0, Disabled);
        }
        if self == Slot::Bottom && support.chamfer_depth {
            refs.extend([ChamferWidth, ChamferDiameter]);
        }
        refs
    }
}

/// One height: a reference plus a signed offset along the operation axis.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Height {
    pub from: Option<Reference>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: f64,
    /// Picked model-frame point for `selection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 3]>,
    /// Width or diameter for the chamfer references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Retraction {
    /// Stay down whenever a proven route along the floor exists, however
    /// long, and otherwise lift as little as possible. Unset, each
    /// transfer takes whichever proven way is quickest.
    Minimum,
    /// Return to the retract height between every pass.
    Full,
}

/// The `heights` operation setting.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Heights {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance: Option<Height>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retract: Option<Height>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed: Option<Height>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Height>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Height>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retraction: Option<Retraction>,
    /// Drilling: put the full diameter at the bottom height and let the
    /// point pass through it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill_tip_through_bottom: Option<bool>,
    /// Drilling with the tip through the bottom: extra full-diameter depth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub break_through_depth: Option<f64>,
}

impl Heights {
    /// Read pins only. Absent or null leaves the strategy's proposal live.
    pub fn from_overrides<'a>(
        overrides: impl super::params::SettingSource<'a>,
    ) -> Result<Option<Self>, String> {
        match overrides.setting(KEY) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => Self::parse(value).map(Some),
        }
    }

    pub fn parse(value: &Value) -> Result<Self, String> {
        let heights =
            Self::deserialize(value).map_err(|error| format!("Invalid heights: {error}"))?;
        heights.check_shape()?;
        Ok(heights)
    }

    pub(crate) fn get(&self, slot: Slot) -> Option<&Height> {
        match slot {
            Slot::Clearance => self.clearance.as_ref(),
            Slot::Retract => self.retract.as_ref(),
            Slot::Feed => self.feed.as_ref(),
            Slot::Top => self.top.as_ref(),
            Slot::Bottom => self.bottom.as_ref(),
        }
        .filter(|height| height.from.is_some())
    }

    pub fn is_empty(&self) -> bool {
        Slot::ALL.iter().all(|slot| self.get(*slot).is_none())
            && self.retraction.is_none()
            && self.drill_tip_through_bottom.is_none()
            && self.break_through_depth.is_none()
    }

    /// Value checks that need no setup or strategy.
    fn check_shape(&self) -> Result<(), String> {
        for slot in Slot::ALL {
            let Some(height) = self.get(slot) else {
                continue;
            };
            let from = height.from.expect("filtered");
            if !height.offset.is_finite() {
                return Err(format!("{} offset must be a finite number.", slot.label()));
            }
            if from.slot() == Some(slot) {
                return Err(format!("{} cannot refer to itself.", slot.label()));
            }
            if from == Reference::Disabled && slot != Slot::Feed {
                return Err(format!(
                    "Only the feed height can be disabled, not the {}.",
                    slot.label().to_lowercase()
                ));
            }
            if matches!(from, Reference::ChamferWidth | Reference::ChamferDiameter) {
                if slot != Slot::Bottom {
                    return Err(format!("{} is a bottom height reference.", from.label()));
                }
                if !height
                    .value
                    .is_some_and(|value| value.is_finite() && value > 0.0)
                {
                    return Err(format!("{} needs a positive value in mm.", from.label()));
                }
            } else if height.value.is_some() {
                return Err(format!("{} takes no value; use the offset.", from.label()));
            }
            match (from, height.point) {
                (Reference::Selection, None) => {
                    return Err(format!(
                        "{} from a selection needs a picked point.",
                        slot.label()
                    ));
                }
                (Reference::Selection, Some(point)) if point.iter().any(|v| !v.is_finite()) => {
                    return Err("The selected point must have finite coordinates.".into());
                }
                (Reference::Selection, Some(_)) | (_, None) => {}
                (_, Some(_)) => {
                    return Err(format!(
                        "{} takes no point; only a selection does.",
                        from.label()
                    ));
                }
            }
        }
        if self
            .break_through_depth
            .is_some_and(|depth| !depth.is_finite() || depth < 0.0)
        {
            return Err("Break-through depth must be zero or more.".into());
        }
        if self.break_through_depth.is_some() && self.drill_tip_through_bottom != Some(true) {
            return Err("Break-through depth applies only with a through exit.".into());
        }
        Ok(())
    }
}

/// The cutting plane used when the exit of a hole is specified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ThroughBottom {
    DrillPoint,
    FlatEnd,
}

/// The upper selection bound is Top. Only Flat also uses the lower
/// selection bound for Bottom. Other finishes have a separate tool depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Flat,
    Contact,
}

impl Band {
    /// Native coordinates represented by the named heights editor.
    pub fn pins(
        self,
        limits: &crate::finish_selection::HeightSpec,
    ) -> impl Iterator<Item = (Slot, f64)> {
        [
            (Slot::Top, limits.top),
            (Slot::Bottom, limits.bottom.filter(|_| self == Self::Flat)),
        ]
        .into_iter()
        .filter_map(|(slot, level)| level.map(|z| (slot, z)))
    }
}

/// Which heights a strategy honors. Anything else is refused rather than
/// silently ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeightSupport {
    pub clearance: bool,
    pub retract: bool,
    pub feed: bool,
    pub top: bool,
    pub bottom: bool,
    /// Height references and defaults relative to selected contours.
    pub contour: bool,
    pub selected_floor: bool,
    pub band: Option<Band>,
    /// Hole top and bottom references, per hole.
    pub holes: bool,
    /// Whether this cycle can deliberately stop at or pass the bottom.
    pub through_bottom: Option<ThroughBottom>,
    /// To chamfer width or diameter, for pointed tools.
    pub chamfer_depth: bool,
    /// Full retraction policy between passes.
    pub retraction: bool,
}

impl HeightSupport {
    pub const MILLING: Self = Self {
        clearance: true,
        retract: true,
        feed: true,
        top: false,
        bottom: false,
        contour: false,
        selected_floor: false,
        band: None,
        holes: false,
        through_bottom: None,
        chamfer_depth: false,
        retraction: true,
    };
    pub const HOLES: Self = Self {
        clearance: true,
        retract: true,
        feed: true,
        top: false,
        bottom: true,
        contour: false,
        selected_floor: false,
        band: None,
        holes: true,
        through_bottom: None,
        chamfer_depth: false,
        retraction: false,
    };
    /// Operations that turn the part while they cut: the clearance is the
    /// radius of the cylinder about the rotary that links stay outside.
    pub const TURNING: Self = Self {
        clearance: true,
        retract: false,
        feed: false,
        top: false,
        bottom: false,
        contour: false,
        selected_floor: false,
        band: None,
        holes: false,
        through_bottom: None,
        chamfer_depth: false,
        retraction: false,
    };
    pub const NONE: Self = Self {
        clearance: false,
        retract: false,
        feed: false,
        top: false,
        bottom: false,
        contour: false,
        selected_floor: false,
        band: None,
        holes: false,
        through_bottom: None,
        chamfer_depth: false,
        retraction: false,
    };

    pub fn for_spec(spec: &StrategySpec) -> Self {
        let has = |setting: &Setting| spec.settings.iter().any(|s| std::ptr::eq(*s, setting));
        if !has(&settings::HEIGHTS) {
            return Self::NONE;
        }
        let mut support = spec.heights;
        // Hole-relative references apply to every hole cycle. Only pointed
        // tools can use a chamfer datum, and only a drill or helical bore
        // implements a choice of exit. Holes accepts both methods.
        support.through_bottom = match spec.native_kind {
            OpKind::Drilling | OpKind::Holes => Some(ThroughBottom::DrillPoint),
            OpKind::Bore => Some(ThroughBottom::FlatEnd),
            _ => None,
        };
        support.chamfer_depth = matches!(
            spec.native_kind,
            OpKind::Spot | OpKind::Drilling | OpKind::Holes
        );
        // A height band limits from below as well as from above.
        support.bottom |= has(&settings::FLOOR_Z) || has(&settings::HEIGHT);
        support.contour = spec.native_kind == OpKind::OutsideProfile;
        support.selected_floor = matches!(spec.native_kind, OpKind::Roughing | OpKind::Facing);
        support.top |= has(&settings::HEIGHT) || support.contour;
        if has(&settings::HEIGHT) {
            support.band = Some(if has(&settings::FLOOR_Z) {
                Band::Contact
            } else {
                Band::Flat
            });
        }
        support
    }

    /// Absolute selection coordinates share the same axis as an Origin pin.
    /// Keep an independent lower contact bound out of the cutting limits.
    pub(crate) fn pins<'a>(
        self,
        kind: OpKind,
        overrides: impl super::params::SettingSource<'a>,
    ) -> Result<Option<Heights>, String> {
        let mut own = Heights::from_overrides(overrides)?;
        if let Some(band) = self.band
            && let Some(value) = overrides
                .setting(settings::HEIGHT.native)
                .filter(|v| !v.is_null())
        {
            let limits = crate::finish_selection::HeightSpec::parse(kind.as_str(), value)?;
            let pins = own.get_or_insert_with(Heights::default);
            for (slot, level) in band.pins(&limits) {
                let pin = if slot == Slot::Top {
                    &mut pins.top
                } else {
                    &mut pins.bottom
                };
                if pin.as_ref().is_none_or(|height| height.from.is_none()) {
                    *pin = Some(Height {
                        from: Some(Reference::Origin),
                        offset: level,
                        ..Height::default()
                    });
                }
            }
        }
        Ok(own)
    }

    /// A picker choice can narrow a shared native strategy to one cycle.
    pub fn for_client(spec: &StrategySpec, id: &str) -> Self {
        if spec.native_kind == OpKind::Holes
            && matches!(super::client_display(id).hole_cycle, super::HoleCycle::Bore)
        {
            return Self::for_spec(OpKind::Bore.spec());
        }
        Self::for_spec(spec)
    }

    fn allows(self, slot: Slot) -> bool {
        match slot {
            Slot::Clearance => self.clearance,
            Slot::Retract => self.retract,
            Slot::Feed => self.feed,
            Slot::Top => self.top,
            Slot::Bottom => self.bottom,
        }
    }

    fn contour_default(self, slot: Slot) -> Option<(Reference, f64)> {
        if !self.contour {
            return None;
        }
        match slot {
            Slot::Feed => Some((Reference::Contour, DEFAULT_FEED_ABOVE_TOP)),
            Slot::Top => Some((Reference::StockTop, 0.0)),
            Slot::Bottom => Some((Reference::Contour, 0.0)),
            _ => None,
        }
    }

    /// The capability list. Use `describe_for` for a strategy's editable defaults.
    pub fn describe(self) -> Value {
        let heights: Vec<_> = Slot::ALL
            .into_iter()
            .map(|slot| {
                let mut description = json!({
                    "key": slot.as_str(),
                    "label": slot.label(),
                    "supported": self.allows(slot),
                    "references": slot.references(self).iter().map(|r| json!({
                        "value": r.as_str(), "label": r.label(),
                    })).collect::<Vec<_>>(),
                });
                // A contour's unedited Top is an automatic schedule input.
                // Stock top remains available as a deliberate reference.
                if slot != Slot::Top
                    && let Some((reference, offset)) = self.contour_default(slot)
                {
                    description["defaultFrom"] = json!(reference.as_str());
                    description["defaultOffset"] = json!(offset);
                }
                description
            })
            .collect();
        json!({
            "heights": heights,
            "retraction": self.retraction,
            "throughBottom": self.through_bottom,
        })
    }
}

/// The surfaces an operation's heights are levels of.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum HeightSurface {
    /// Planes across the operation's tool axis: a level is a signed
    /// distance along the axis from the chart origin.
    #[default]
    Plane,
    /// Cylinders about the rotary axis that turns the part while the
    /// operation cuts: a level is a radius from that axis.
    Cylinder,
}

/// Operation-local levels the references measure from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightFrame {
    pub surface: HeightSurface,
    pub stock_top: f64,
    pub stock_bottom: f64,
    pub model_top: f64,
    pub model_bottom: f64,
    /// Chart origin in the model frame, or a point on the rotary axis.
    pub origin: [f64; 3],
    /// Unit tool axis in the model frame, pointing from tip to spindle, or
    /// the rotary axis's direction.
    pub axis: [f64; 3],
}

impl HeightFrame {
    /// Read an operation-local setup: `stock` and `part_bounds` in the
    /// chart, and `origin_model`/`rotation` locating that chart. When the
    /// chart has exact stock levels, they take precedence over the enclosure.
    pub fn from_setup(setup: &Value) -> Result<Self, String> {
        let level = |value: &Value, what: &str| {
            value
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("The setup has no {what} level for heights."))
        };
        let origin: [f64; 3] = serde_json::from_value(setup["origin_model"].clone())
            .map_err(|_| "The setup has no origin for heights.".to_string())?;
        let axis: [f64; 3] = serde_json::from_value(setup["rotation"][2].clone())
            .map_err(|_| "The setup has no tool axis for heights.".to_string())?;
        let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
        if !(length.is_finite() && length > 1e-9) {
            return Err("The setup tool axis is invalid.".into());
        }
        let stock = &setup["stock"];
        let [stock_bottom, stock_top] = if let Some(levels) = setup.get(STOCK_LEVELS) {
            [
                level(&levels[0], "stock bottom")?,
                level(&levels[1], "stock top")?,
            ]
        } else {
            [
                level(&stock["min"][2], "stock bottom")?,
                level(&stock["max"][2], "stock top")?,
            ]
        };
        let part = &setup["part_bounds"];
        Ok(Self {
            surface: HeightSurface::Plane,
            stock_top,
            stock_bottom,
            model_top: level(&part["max"][2], "model top")?,
            model_bottom: level(&part["min"][2], "model bottom")?,
            origin,
            axis: axis.map(|v| v / length),
        })
    }

    /// The frame an operation's heights are measured in: radii from the
    /// setup's rotary line for an operation that turns the part while it
    /// cuts, planes along the operation's tool axis otherwise.
    pub fn for_operation(kind: OpKind, setup: &Value) -> Result<Self, String> {
        let line = &setup["rotary_line"];
        if !(super::turns_during_cut(kind) && line.is_object()) {
            return Self::from_setup(setup);
        }
        let vector = |key: &str| {
            serde_json::from_value::<[f64; 3]>(line[key].clone())
                .map_err(|_| "The setup's rotary axis is incomplete.".to_string())
        };
        let radius = |key: &str| {
            line[key]
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| "The setup's rotary axis is incomplete.".to_string())
        };
        Ok(Self {
            surface: HeightSurface::Cylinder,
            stock_top: radius("stock_radius")?,
            stock_bottom: 0.0,
            model_top: radius("model_max_radius")?,
            model_bottom: radius("model_min_radius")?,
            origin: vector("point")?,
            axis: vector("direction")?,
        })
    }

    /// Level of a model-frame point: along the operation axis, or its
    /// distance from the rotary axis.
    pub fn level_of(&self, point: [f64; 3]) -> f64 {
        let along: f64 = (0..3)
            .map(|i| (point[i] - self.origin[i]) * self.axis[i])
            .sum();
        match self.surface {
            HeightSurface::Plane => along,
            HeightSurface::Cylinder => (0..3)
                .map(|i| (point[i] - self.origin[i] - self.axis[i] * along).powi(2))
                .sum::<f64>()
                .sqrt(),
        }
    }

    /// Model-frame point on the axis through the chart origin at a level.
    pub fn point_at(&self, level: f64) -> [f64; 3] {
        [0, 1, 2].map(|i| self.origin[i] + self.axis[i] * level)
    }
}

/// Which end of each hole a hole-relative height measures from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HoleAnchor {
    Top,
    Bottom,
}

/// A resolved height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    /// Signed level along the operation axis, in the operation chart.
    At(f64),
    /// Offset from each hole's own top or bottom.
    Hole { anchor: HoleAnchor, offset: f64 },
    /// Pointed-tool depth that cuts a chamfer or countersink, per hole.
    Chamfer {
        diameter: bool,
        value: f64,
        offset: f64,
    },
    /// Feed height disabled.
    Disabled,
}

impl Level {
    pub fn at(self) -> Option<f64> {
        match self {
            Self::At(z) => Some(z),
            _ => None,
        }
    }

    fn offset(self, by: f64) -> Self {
        match self {
            Self::At(z) => Self::At(z + by),
            Self::Hole { anchor, offset } => Self::Hole {
                anchor,
                offset: offset + by,
            },
            Self::Chamfer {
                diameter,
                value,
                offset,
            } => Self::Chamfer {
                diameter,
                value,
                offset: offset + by,
            },
            Self::Disabled => Self::Disabled,
        }
    }

    fn describe(self) -> Value {
        match self {
            Self::At(z) => json!({"z": round(z)}),
            Self::Hole { anchor, offset } => json!({"hole": anchor, "offset": round(offset)}),
            Self::Chamfer {
                diameter,
                value,
                offset,
            } => json!({
                (if diameter { "chamferDiameter" } else { "chamferWidth" }): value,
                "offset": round(offset),
            }),
            Self::Disabled => json!({"disabled": true}),
        }
    }
}

fn round(value: f64) -> f64 {
    (value * 1e4).round() / 1e4
}

/// Heights resolved in an operation's frame. Motion-dependent choices stay
/// with the strategy until the stock and cutter are known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    levels: [Option<Level>; 5],
    /// Per-operation reference overriding the static contour default.
    bottom_default: Option<Reference>,
    /// The surfaces the levels are on, with the rotary axis for cylinders.
    pub surface: HeightSurface,
    pub axis_point: [f64; 3],
    pub axis_direction: [f64; 3],
    pub retraction: Option<Retraction>,
    pub drill_tip_through_bottom: Option<bool>,
    pub break_through_depth: Option<f64>,
}

impl Resolved {
    pub fn get(&self, slot: Slot) -> Option<Level> {
        self.levels[slot.index()]
    }

    pub fn at(&self, slot: Slot) -> Option<f64> {
        self.get(slot).and_then(Level::at)
    }

    /// Readout for the settings pane: resolved levels of the set heights.
    pub fn readout(&self) -> Value {
        let mut out = Map::new();
        for slot in Slot::ALL {
            if let Some(level) = self.get(slot) {
                out.insert(slot.as_str().into(), level.describe());
            }
        }
        if let Some(reference) = self.bottom_default
            && let Some(bottom) = out.get_mut(Slot::Bottom.as_str())
        {
            bottom["defaultFrom"] = json!(reference.as_str());
        }
        Value::Object(out)
    }
}

impl Heights {
    /// Resolve every set height against the operation frame and check that
    /// the strategy honors it and the levels are in a workable order.
    pub fn resolve(
        &self,
        frame: &HeightFrame,
        support: HeightSupport,
        strategy: &str,
    ) -> Result<Resolved, String> {
        self.resolve_at(frame, support, strategy, None)
    }

    fn resolve_at(
        &self,
        frame: &HeightFrame,
        support: HeightSupport,
        strategy: &str,
        contour: Option<f64>,
    ) -> Result<Resolved, String> {
        let not_used = |what: &str| format!("{what} is not used by {strategy} yet.");
        for slot in Slot::ALL {
            if self.get(slot).is_some() && !support.allows(slot) {
                return Err(not_used(slot.label()));
            }
        }
        if self.retraction == Some(Retraction::Full) && !support.retraction {
            return Err(not_used("Full retraction"));
        }
        if self.drill_tip_through_bottom.is_some() && support.through_bottom.is_none() {
            return Err(not_used("Hole exit control"));
        }
        let mut resolver = Resolver {
            heights: self,
            frame,
            support,
            contour,
            visiting: Vec::new(),
        };
        let mut levels = [None; 5];
        for slot in Slot::ALL {
            if self.get(slot).is_some()
                || (contour.is_some() && support.contour_default(slot).is_some())
            {
                levels[slot.index()] = Some(resolver.level(slot)?);
            }
        }
        let resolved = Resolved {
            levels,
            bottom_default: None,
            surface: frame.surface,
            axis_point: frame.origin,
            axis_direction: frame.axis,
            retraction: self.retraction,
            drill_tip_through_bottom: self.drill_tip_through_bottom,
            break_through_depth: self.break_through_depth,
        };
        resolved.check_order(support)?;
        resolved.check_kinds()?;
        Ok(resolved)
    }
}

struct Resolver<'a> {
    heights: &'a Heights,
    frame: &'a HeightFrame,
    support: HeightSupport,
    contour: Option<f64>,
    visiting: Vec<Slot>,
}

impl Resolver<'_> {
    fn level(&mut self, slot: Slot) -> Result<Level, String> {
        if self.visiting.contains(&slot) {
            let names: Vec<_> = self
                .visiting
                .iter()
                .map(|s| s.label().to_lowercase())
                .collect();
            return Err(format!(
                "Heights refer to each other in a loop: {} and back.",
                names.join(", ")
            ));
        }
        self.visiting.push(slot);
        let level = match self.heights.get(slot) {
            Some(height) => self.height(slot, height),
            None => self.default(slot),
        };
        self.visiting.pop();
        level
    }

    /// Fusion's defaults, used only when a set height refers to this one.
    fn default(&mut self, slot: Slot) -> Result<Level, String> {
        if let Some((from, offset)) = self.support.contour_default(slot)
            && self.contour.is_some()
        {
            return self.height(
                slot,
                &Height {
                    from: Some(from),
                    offset,
                    ..Height::default()
                },
            );
        }
        Ok(match slot {
            Slot::Clearance => self
                .level(Slot::Retract)?
                .offset(DEFAULT_CLEARANCE_ABOVE_RETRACT),
            Slot::Retract => Level::At(self.frame.stock_top + DEFAULT_RETRACT_ABOVE_STOCK),
            Slot::Feed => self.level(Slot::Top)?.offset(DEFAULT_FEED_ABOVE_TOP),
            Slot::Top => Level::At(self.frame.stock_top),
            Slot::Bottom if self.support.holes => Level::Hole {
                anchor: HoleAnchor::Bottom,
                offset: 0.,
            },
            Slot::Bottom => Level::At(self.frame.model_bottom),
        })
    }

    fn height(&mut self, slot: Slot, height: &Height) -> Result<Level, String> {
        let from = height.from.expect("set heights have a reference");
        let frame = self.frame;
        let base = match from {
            Reference::StockTop => Level::At(frame.stock_top),
            Reference::StockBottom => Level::At(frame.stock_bottom),
            Reference::StockCenter => match frame.surface {
                HeightSurface::Plane => Level::At(frame.stock_bottom.midpoint(frame.stock_top)),
                HeightSurface::Cylinder => {
                    return Err("Stock center requires a planar height.".into());
                }
            },
            Reference::ModelTop => Level::At(frame.model_top),
            Reference::ModelBottom => Level::At(frame.model_bottom),
            Reference::Origin => Level::At(0.0),
            Reference::Contour => {
                if !self.support.contour {
                    return Err("Selected contour(s) is only available for 2D Contour.".into());
                }
                Level::At(
                    self.contour
                        .ok_or("Select a contour to resolve its height.")?,
                )
            }
            Reference::SelectedFloor => {
                if !self.support.selected_floor {
                    return Err("Selected floor requires a facing or roughing operation.".into());
                }
                Level::At(
                    self.contour
                        .ok_or("Select a machining floor to resolve its height.")?,
                )
            }
            Reference::Selection => Level::At(frame.level_of(height.point.expect("checked"))),
            Reference::HoleTop | Reference::HoleBottom => {
                if !self.support.holes {
                    return Err(format!(
                        "{} is only available for hole operations.",
                        from.label()
                    ));
                }
                Level::Hole {
                    anchor: if from == Reference::HoleTop {
                        HoleAnchor::Top
                    } else {
                        HoleAnchor::Bottom
                    },
                    offset: 0.0,
                }
            }
            Reference::ChamferWidth | Reference::ChamferDiameter => {
                if !self.support.chamfer_depth {
                    return Err(format!(
                        "{} is only available for hole operations.",
                        from.label()
                    ));
                }
                Level::Chamfer {
                    diameter: from == Reference::ChamferDiameter,
                    value: height.value.expect("checked"),
                    offset: 0.0,
                }
            }
            Reference::Disabled => return Ok(Level::Disabled),
            Reference::Clearance
            | Reference::Retract
            | Reference::Feed
            | Reference::Top
            | Reference::Bottom => {
                let other = from.slot().expect("height reference");
                match self.level(other)? {
                    Level::Disabled => {
                        return Err(format!(
                            "{} refers to the feed height, which is disabled.",
                            slot.label()
                        ));
                    }
                    level => level,
                }
            }
        };
        Ok(base.offset(height.offset))
    }
}

impl Resolved {
    /// Clearance ≥ retract ≥ feed ≥ top > bottom, where both are planes.
    fn check_order(&self, support: HeightSupport) -> Result<(), String> {
        let contour = support.contour;
        let pairs = [
            (Slot::Clearance, Slot::Retract, false),
            (Slot::Retract, Slot::Feed, false),
            (Slot::Retract, Slot::Top, false),
            (Slot::Feed, Slot::Top, false),
            (Slot::Clearance, Slot::Top, false),
            (Slot::Top, Slot::Bottom, true),
            (Slot::Feed, Slot::Bottom, true),
            (Slot::Retract, Slot::Bottom, true),
            (Slot::Clearance, Slot::Bottom, true),
        ];
        for (upper, lower, strict) in pairs {
            // A contour's feed transition can lie inside its cutting band.
            if contour && upper == Slot::Feed && matches!(lower, Slot::Top | Slot::Bottom) {
                continue;
            }
            // A stock-top guide and a single selected flat can be a
            // zero-width band. A cutting depth still needs material.
            let single_level = contour || support.band == Some(Band::Flat);
            let strict = strict && !(single_level && upper == Slot::Top && lower == Slot::Bottom);
            let (Some(Level::At(high)), Some(Level::At(low))) = (self.get(upper), self.get(lower))
            else {
                continue;
            };
            let bad = if strict {
                high <= low + 1e-9
            } else {
                high < low - 1e-9
            };
            if bad {
                return Err(format!(
                    "{} ({high:.3} mm) must be {} {} ({low:.3} mm).",
                    upper.label(),
                    if strict { "above" } else { "at or above" },
                    lower.label().to_lowercase(),
                ));
            }
        }
        if let (
            Some(Level::Hole {
                anchor: a,
                offset: high,
            }),
            Some(Level::Hole {
                anchor: b,
                offset: low,
            }),
        ) = (self.get(Slot::Retract), self.get(Slot::Bottom))
            && a == b
            && high <= low
        {
            return Err("Retract height must be above the bottom height at every hole.".into());
        }
        Ok(())
    }

    /// Heights that a hole cycle needs as one plane.
    fn check_kinds(&self) -> Result<(), String> {
        for slot in [Slot::Clearance, Slot::Feed, Slot::Top] {
            if matches!(
                self.get(slot),
                Some(Level::Hole { .. } | Level::Chamfer { .. })
            ) {
                return Err(format!(
                    "{} must be one plane for all holes. Measure it from the stock, model or a selection.",
                    slot.label()
                ));
            }
        }
        if matches!(self.get(Slot::Retract), Some(Level::Chamfer { .. })) {
            return Err("Retract height cannot be measured from a chamfer depth.".into());
        }
        if matches!(
            self.get(Slot::Retract),
            Some(Level::Hole {
                anchor: HoleAnchor::Bottom,
                ..
            })
        ) {
            return Err("Measure the retract height from the hole top, not its bottom.".into());
        }
        if self.drill_tip_through_bottom.is_some()
            && matches!(self.get(Slot::Bottom), Some(Level::Chamfer { .. }))
        {
            return Err("Hole exit control does not apply to a chamfer depth.".into());
        }
        Ok(())
    }
}

/// Resolve an operation's heights, when it has any, in its own frame.
pub fn resolve_for<'a>(
    kind: OpKind,
    overrides: impl super::params::SettingSource<'a>,
    setup: &Value,
) -> Result<Option<Resolved>, String> {
    resolve_for_contour(kind, overrides, setup, None)
}

/// Whether planning can substitute a stock-proven local wall top. Heights
/// authored in terms of Top keep their resolved reference for the whole plan.
pub(crate) fn automatic_contour_top<'a>(
    overrides: impl super::params::SettingSource<'a>,
) -> Result<bool, String> {
    let authored = Heights::from_overrides(overrides)?.unwrap_or_default();
    Ok(authored.get(Slot::Top).is_none()
        && !Slot::ALL.into_iter().any(|slot| {
            authored
                .get(slot)
                .is_some_and(|height| height.from == Some(Reference::Top))
        }))
}

/// Resolve contour-dependent slots against one selected boundary in chart Z.
pub(crate) fn resolve_for_contour<'a>(
    kind: OpKind,
    overrides: impl super::params::SettingSource<'a>,
    setup: &Value,
    contour: Option<f64>,
) -> Result<Option<Resolved>, String> {
    let support = HeightSupport::for_spec(kind.spec());
    let mut own = support.pins(kind, overrides)?;
    if (kind == OpKind::OutsideProfile && contour.is_some()
        || matches!(kind, OpKind::Roughing | OpKind::Facing) && own.is_some())
        && let Some(bottom) = overrides
            .setting(settings::FLOOR_Z.native)
            .and_then(Value::as_f64)
    {
        let heights = own.get_or_insert_with(Heights::default);
        if heights.get(Slot::Bottom).is_none() {
            heights.bottom = Some(Height {
                from: Some(Reference::Origin),
                offset: bottom,
                ..Height::default()
            });
        }
    }
    // A tabbed profile cuts the gaps to its reference plane unless the
    // operator has set a bottom. Keep explicit references live, including
    // a deliberate choice to follow the selected contour.
    let mut bottom_default = None;
    if kind == OpKind::OutsideProfile
        && let Some(tabs) = overrides.setting(settings::TABS.native)
        && let Some(plane) = super::params::tab_plane(tabs)?
    {
        let reference = match plane {
            crate::intent::TabPlane::StockBottom => Reference::StockBottom,
            crate::intent::TabPlane::StockCenter => Reference::StockCenter,
        };
        if reference == Reference::StockCenter
            && overrides
                .setting(settings::BREAKTHROUGH.native)
                .and_then(Value::as_f64)
                .is_some_and(|distance| distance > 0.)
        {
            return Err("Breakthrough cuts past the stock bottom. Clear it and use a negative Bottom height offset from Stock center for overlap.".into());
        }
        bottom_default = Some(reference);
        let heights = own.get_or_insert_with(Heights::default);
        if heights.get(Slot::Bottom).is_none() {
            heights.bottom = Some(Height {
                from: Some(reference),
                ..Height::default()
            });
        }
    }
    let heights = own.unwrap_or_default();
    if heights.is_empty() && (kind != OpKind::OutsideProfile || contour.is_none()) {
        return Ok(None);
    }
    let spec = kind.spec();
    let frame = HeightFrame::for_operation(kind, setup)?;
    let mut resolved = heights.resolve_at(&frame, support, spec.ui_kinds[0].label, contour)?;
    resolved.bottom_default = bottom_default;
    Ok(Some(resolved))
}

/// Resolve the path-wide heights after its target has been projected into
/// the operation chart. Independent wall bands retain their own cut limits.
pub(crate) fn resolve_for_target<'a>(
    kind: OpKind,
    overrides: impl super::params::SettingSource<'a>,
    setup: &Value,
    target: &Value,
) -> Result<Option<Resolved>, String> {
    if kind != OpKind::OutsideProfile {
        return resolve_for_contour(
            kind,
            overrides,
            setup,
            defaults::selected_floor(kind, target),
        );
    }
    let walls = super::super::contour::has_walls(target);
    let mut anchors = crate::feature_groups::regions(target)
        .iter()
        .flat_map(|region| {
            let selection = region["contour_z"].as_f64();
            if walls {
                return region["wall_bands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|band| selection.or_else(|| band["floor_z"].as_f64()))
                    .collect::<Vec<_>>();
            }
            selection
                .or_else(|| region["selected_floor_z"].as_f64())
                .or_else(|| region["floor_z"].as_f64())
                .into_iter()
                .collect()
        });
    let Some(first) = anchors.next() else {
        return resolve_for(kind, overrides, setup);
    };
    let mut resolved = resolve_for_contour(kind, overrides, setup, Some(first))?
        .expect("contour heights have defaults");
    for anchor in anchors {
        let other = resolve_for_contour(kind, overrides, setup, Some(anchor))?
            .expect("contour heights have defaults");
        for slot in Slot::ALL {
            if let (Some(a), Some(b)) = (resolved.at(slot), other.at(slot)) {
                if !walls && matches!(slot, Slot::Top | Slot::Bottom) && (a - b).abs() > 1e-7 {
                    return Err(format!(
                        "Selected contours resolve to different {} levels. Set a common height or use separate operations.",
                        slot.label().to_lowercase()
                    ));
                }
                // The deepest wall bottom is a summary. Linked motion uses
                // the highest transition so rapid is never extended downward.
                resolved.levels[slot.index()] = Some(Level::At(if slot == Slot::Bottom {
                    a.min(b)
                } else {
                    a.max(b)
                }));
            }
        }
    }
    Ok(Some(resolved))
}

/// Write the plane heights an operation's planner already reads into its
/// overrides, so planning, posting and stock checks all see one value.
/// Returns the readout, or None when the operation has no heights.
pub fn apply(
    kind: OpKind,
    overrides: &mut Map<String, Value>,
    setup: &Value,
) -> Result<Option<Value>, String> {
    apply_target(kind, overrides, setup, &Value::Null)
}

pub(crate) fn apply_target(
    kind: OpKind,
    overrides: &mut Map<String, Value>,
    setup: &Value,
    target: &Value,
) -> Result<Option<Value>, String> {
    let Some(resolved) = resolve_for_target(kind, &*overrides, setup, target)? else {
        return Ok(None);
    };
    if kind == OpKind::OutsideProfile {
        let authored = Heights::from_overrides(&*overrides)?.unwrap_or_default();
        if authored.get(Slot::Bottom).is_some() {
            if overrides
                .get(settings::FLOOR_Z.native)
                .is_some_and(|v| !v.is_null())
            {
                return Err(
                    "Set the contour bottom once, in Heights or as a separate depth.".into(),
                );
            }
            if overrides
                .get(settings::BREAKTHROUGH.native)
                .and_then(Value::as_f64)
                .is_some_and(|depth| depth > 0.0)
            {
                return Err("Choose either Breakthrough or an explicit bottom height".into());
            }
        }
        if let Some(z) = resolved.at(Slot::Clearance) {
            overrides.insert(settings::CLEARANCE.native.into(), json!(z));
        }
        // Free guides share one explicit bottom; pass it through the sizing
        // and vise checks. Wall bands resolve their own bottoms when planned.
        if !super::super::contour::has_walls(target)
            && authored.get(Slot::Bottom).is_some()
            && let Some(z) = resolved.at(Slot::Bottom)
        {
            overrides.insert(settings::FLOOR_Z.native.into(), json!(z));
        }
        return Ok(Some(resolved.readout()));
    }
    // Never overwrite a conflicting native setting with the nested height.
    // Applying the same resolved values twice is harmless.
    if let Some(enabled) = resolved.drill_tip_through_bottom
        && let Some(value) = overrides.get(settings::BREAKTHROUGH.native)
        && !value.is_null()
        && (!enabled
            || resolved
                .break_through_depth
                .is_some_and(|d| value.as_f64() != Some(d)))
    {
        return Err("Set breakthrough once, either in Heights or as a separate depth.".into());
    }
    // Radii about the rotary are applied when the operation links.
    if resolved.surface == HeightSurface::Cylinder {
        return Ok(Some(resolved.readout()));
    }
    if let Some(z) = resolved.at(Slot::Clearance) {
        overrides.insert(settings::CLEARANCE.native.into(), json!(z));
    }
    let band_bottom = HeightSupport::for_spec(kind.spec()).band == Some(Band::Flat);
    // A native coordinate is projected as an Origin reference for lookup,
    // not a new assignment. Leave the input intact unless a named height
    // actually moves that end of the band, including Flat's [low, high].
    let band = |overrides: &mut Map<String, Value>, slot: Slot, z: f64| {
        let height = overrides
            .entry(settings::HEIGHT.native)
            .or_insert(Value::Null);
        let level = if height.is_array() {
            &mut height[usize::from(slot == Slot::Top)]
        } else {
            &mut height[slot.as_str()]
        };
        if level.as_f64() != Some(z) {
            *level = json!(z);
        }
    };
    if let Some(z) = resolved.at(Slot::Bottom) {
        if band_bottom {
            band(overrides, Slot::Bottom, z);
        } else {
            overrides.insert(settings::FLOOR_Z.native.into(), json!(z));
        }
    }
    if let Some(z) = resolved.at(Slot::Top) {
        band(overrides, Slot::Top, z);
    }
    if resolved.drill_tip_through_bottom == Some(true)
        && let Some(depth) = resolved.break_through_depth
    {
        overrides.insert(settings::BREAKTHROUGH.native.into(), json!(depth));
    }
    Ok(Some(resolved.readout()))
}

#[cfg(test)]
mod tests;
