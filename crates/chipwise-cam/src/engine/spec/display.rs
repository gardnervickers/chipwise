//! Workbench display rules shared by the native and client kind lookups.

use super::settings;

#[derive(Clone, Copy)]
pub struct DisplaySpec {
    pub calculated_params: CalculatedParams,
    pub flat_finish_stock_limits: bool,
    pub hole_cycles: Option<&'static HoleDisplay>,
}

impl DisplaySpec {
    pub(super) const DEFAULT: Self = Self {
        calculated_params: CalculatedParams::None,
        flat_finish_stock_limits: false,
        hole_cycles: None,
    };

    pub(super) const fn params(calculated_params: CalculatedParams) -> Self {
        Self {
            calculated_params,
            ..Self::DEFAULT
        }
    }
}

/// Additional calculated parameters shown for an exact native kind.
#[derive(Clone, Copy)]
pub enum CalculatedParams {
    None,
    Facing,
    Roughing,
    Chamfer,
    Depth {
        top: &'static str,
        bottom: &'static str,
    },
    Thread,
}

#[derive(Clone, Copy)]
pub enum DisplayName {
    Title,
    Fixed(&'static str),
    Diameter {
        name: &'static str,
        for_geometry: Option<(&'static str, &'static str)>,
    },
}

/// Rules for the exact kind shown in the workbench, including draft edits.
#[derive(Clone, Copy)]
pub struct ClientDisplay {
    pub name: DisplayName,
    pub chip_load_unit: ChipLoadUnit,
    pub feed_from_pitch: bool,
    /// Override that drives Ra when this surface finish reports pass spacing.
    pub finish_spacing: &'static str,
    pub(super) hole_cycle: HoleCycle,
    /// Whether a positive depth is a length in the setup sheet.
    pub(super) depth_is_length: bool,
}

impl ClientDisplay {
    pub(super) const DEFAULT: Self = Self {
        name: DisplayName::Title,
        chip_load_unit: ChipLoadUnit::PerTooth,
        feed_from_pitch: false,
        finish_spacing: settings::STEPOVER.client,
        hole_cycle: HoleCycle::None,
        depth_is_length: false,
    };

    pub(super) const PER_REV: Self = Self {
        chip_load_unit: ChipLoadUnit::PerRev,
        ..Self::DEFAULT
    };

    pub(super) const TAP: Self = Self {
        feed_from_pitch: true,
        ..Self::PER_REV
    };

    pub(super) const WATERLINE: Self = Self {
        finish_spacing: settings::STEPDOWN.client,
        ..Self::named("Waterline finish")
    };

    pub(super) const DRILL: Self = Self {
        chip_load_unit: ChipLoadUnit::PerRev,
        ..Self::diameter("Drill")
    };

    pub(super) const BORE: Self = Self {
        name: DisplayName::Diameter {
            name: "Helical bore",
            for_geometry: Some(("counterbore", "Counterbore")),
        },
        ..Self::DEFAULT
    };

    pub(super) const fn named(name: &'static str) -> Self {
        Self {
            name: DisplayName::Fixed(name),
            ..Self::DEFAULT
        }
    }

    pub(super) const fn diameter(name: &'static str) -> Self {
        Self {
            name: DisplayName::Diameter {
                name,
                for_geometry: None,
            },
            ..Self::DEFAULT
        }
    }

    pub(super) const fn with_hole_cycle(
        self,
        hole_cycle: HoleCycle,
        depth_is_length: bool,
    ) -> Self {
        Self {
            hole_cycle,
            depth_is_length,
            ..self
        }
    }
}

/// Cycle family of the operation shown in the workbench, independent of NC words.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HoleCycle {
    #[default]
    None,
    Drill,
    Peck,
    Spot,
    Tap,
    Bore,
    Counterbore,
    Ream,
    ThreadMill,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChipLoadUnit {
    PerTooth,
    PerRev,
}

impl ChipLoadUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PerTooth => "mm/tooth",
            Self::PerRev => "mm/rev",
        }
    }
}

pub struct HoleDisplay {
    default_kind: &'static str,
    methods: &'static [HoleMethodDisplay],
}

struct HoleMethodDisplay {
    method: &'static str,
    kind: &'static str,
    pecked_kind: Option<&'static str>,
    chip_load_unit: Option<ChipLoadUnit>,
}

impl HoleDisplay {
    fn method(&self, method: &str) -> Option<&HoleMethodDisplay> {
        self.methods.iter().find(|entry| entry.method == method)
    }

    pub fn kind(&self, method: Option<&str>, peck: Option<f64>) -> &'static str {
        let Some(method) = method.and_then(|method| self.method(method)) else {
            return self.default_kind;
        };
        if peck.is_some_and(|depth| depth > 0.)
            && let Some(kind) = method.pecked_kind
        {
            return kind;
        }
        method.kind
    }
}

pub(super) const HOLE_CYCLES: HoleDisplay = HoleDisplay {
    default_kind: "drill",
    methods: &[
        HoleMethodDisplay {
            method: "drilling",
            kind: "drill",
            pecked_kind: Some("peck"),
            chip_load_unit: Some(ChipLoadUnit::PerRev),
        },
        HoleMethodDisplay {
            method: "tapping",
            kind: "tap",
            pecked_kind: None,
            chip_load_unit: Some(ChipLoadUnit::PerRev),
        },
        HoleMethodDisplay {
            method: "bore",
            kind: "bore",
            pecked_kind: None,
            chip_load_unit: Some(ChipLoadUnit::PerTooth),
        },
        // Generic holes keep the drill display for these calculated methods.
        HoleMethodDisplay {
            method: "spot",
            kind: "drill",
            pecked_kind: None,
            chip_load_unit: Some(ChipLoadUnit::PerRev),
        },
        HoleMethodDisplay {
            method: "counterbore",
            kind: "drill",
            pecked_kind: None,
            chip_load_unit: None,
        },
        HoleMethodDisplay {
            method: "thread_mill",
            kind: "drill",
            pecked_kind: None,
            chip_load_unit: Some(ChipLoadUnit::PerTooth),
        },
    ],
};

/// An engine-reported hole method takes precedence over the visible client
/// kind, which may have been changed in a draft.
pub fn calculated_chip_load_unit(method: &str) -> Option<ChipLoadUnit> {
    HOLE_CYCLES.method(method)?.chip_load_unit
}
