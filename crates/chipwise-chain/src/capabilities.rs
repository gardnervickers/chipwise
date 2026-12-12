//! Strategy capability claims observed through this chain.
//!
//! Each claim records what one strategy did on the gate's small chart-local
//! coupons, planned, linked and lowered through this chain for one chart,
//! axis mode and machine profile. The evidence covers those coupons only. A
//! pass does not promise that other geometry will plan, and a refusal names
//! the exact typed finding code those inputs produced, at whichever stage
//! refused them. A cell with no claim has no evidence either way: it is
//! absent, not refused.
//!
//! [`Strategy::supported`] is the passing cells, projected from the claims at
//! compile time in catalogue order.

use std::fmt;

mod catalogue;

// The strategy registry: each documented variant and its catalogue claims, in
// matrix order. It emits the enum, `ALL`, `name` and the claim entries, so
// every variant is listed in `ALL` and reaches the gate.
macro_rules! strategies {
    ($($(#[$doc:meta])* $variant:ident => $claims:ident,)+) => {
        /// A library strategy exercised by the gate's coupon matrix.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Strategy {
            $($(#[$doc])* $variant,)+
        }

        impl Strategy {
            /// Every strategy in matrix order.
            pub const ALL: &'static [Strategy] = &[$(Self::$variant),+];

            /// The strategy's library name.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant),)+
                }
            }

            // The claims and their passing cells, projected at compile time.
            const fn entry(self) -> (&'static [Claim], &'static [Cell]) {
                match self {
                    $(Self::$variant => {
                        const SUPPORTED: [Cell; passing(catalogue::$claims)] =
                            project(catalogue::$claims);
                        (catalogue::$claims, &SUPPORTED as &[Cell])
                    })+
                }
            }
        }
    };
}

strategies! {
    /// Planar facing.
    Facing => FACING,
    /// Contour along part edges.
    Contour => CONTOUR,
    /// Contour along stock sections.
    StockContour => STOCK_CONTOUR,
    /// A supplied tip path.
    Trace => TRACE,
    /// Hole cycles.
    Holes => HOLES,
    /// Flat floor finishing.
    Floor => FLOOR,
    /// Wall finishing.
    Wall => WALL,
    /// Edge chamfering.
    Chamfer => CHAMFER,
    /// Slot milling.
    Slot => SLOT,
    /// Parallel surface finishing.
    Parallel => PARALLEL,
    /// Waterline surface finishing.
    Waterline => WATERLINE,
    /// Waterline levels on steep slopes and parallel rows on shallow ones,
    /// joined into one toolpath.
    SteepShallow => STEEP_SHALLOW,
    /// Scallop surface finishing.
    Scallop => SCALLOP,
    /// Rest finishing.
    Rest => REST,
    /// Rest roughing.
    RestRough => REST_ROUGH,
    /// Pencil finishing.
    Pencil => PENCIL,
    /// Swarf finishing.
    Swarf => SWARF,
    /// A pocket with radial walls wrapped around the rotary.
    WrappedPocket => WRAPPED_POCKET,
    /// A tip path engraved into a bar, its groove authorized.
    WrappedTrace => WRAPPED_TRACE,
    /// Roughing a bar in cylinder levels about the rotary.
    RotaryRough => ROTARY_ROUGH,
    /// Finishing passes guided around the rotary.
    RotaryFinish => ROTARY_FINISH,
}

/// The chart a strategy cuts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartKind {
    /// A plane normal to the setup's tool axis.
    Plane,
    /// A plane indexed away from the setup's tool axis.
    Tilted,
    /// A cylinder about the rotary axis.
    Cylinder,
}

/// How the tool axis is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AxisMode {
    /// One requested axis for the whole operation.
    Fixed,
    /// A guide-only policy leaning from the surface normal.
    LeadLean,
    /// Contact geometry determines the tool direction at each solved pose.
    SolverOwned,
    /// The guide policy follows the radial field, including any contact offset.
    Radial,
}

/// A machine profile the claims were lowered through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Machine {
    /// Three linear axes.
    Xyz,
    /// Three linear axes and an A table.
    XyzaTable,
    /// Three linear axes with A and C tables.
    XyzacTableTable,
}

impl Machine {
    /// The kinematics profile name.
    pub const fn profile(self) -> &'static str {
        match self {
            Self::Xyz => "xyz",
            Self::XyzaTable => "xyza-table",
            Self::XyzacTableTable => "xyzac-table-table",
        }
    }
}

/// The observed outcome of one claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Expect {
    /// Planning and lowering produced cutting motion.
    Pass,
    /// The chain refused with this exact typed finding code.
    RefuseCode(&'static str),
    /// The strategy's modes, each named, observed differently on the cell,
    /// in the gate's mode order. Never a supported cell, even where some
    /// mode passes.
    Modes(&'static [(&'static str, Expect)]),
}

impl fmt::Display for Expect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pass => f.write_str("pass"),
            Self::RefuseCode(code) => write!(f, "refusal code {code}"),
            Self::Modes(modes) => {
                f.write_str("modes ")?;
                for (index, (name, expect)) in modes.iter().enumerate() {
                    let separator = if index == 0 { "" } else { "; " };
                    write!(f, "{separator}{name}: {expect}")?;
                }
                Ok(())
            }
        }
    }
}

/// A chart, axis mode and machine.
pub type Cell = (ChartKind, AxisMode, Machine);

/// A cell and its observed outcome.
pub type Claim = (ChartKind, AxisMode, Machine, Expect);

impl Strategy {
    /// Every observed claim for this strategy.
    pub const fn claims(self) -> &'static [Claim] {
        self.entry().0
    }

    /// The passing cells, in the order the claims list them.
    pub const fn supported(self) -> &'static [Cell] {
        self.entry().1
    }

    /// The observed outcome on a cell, or `None` when it has no claim.
    pub fn lookup(self, (chart, axis, machine): Cell) -> Option<Expect> {
        self.claims()
            .iter()
            .find(|claim| (claim.0, claim.1, claim.2) == (chart, axis, machine))
            .map(|claim| claim.3)
    }
}

const fn passing(claims: &[Claim]) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < claims.len() {
        if matches!(claims[i].3, Expect::Pass) {
            count += 1;
        }
        i += 1;
    }
    count
}

const fn project<const N: usize>(claims: &[Claim]) -> [Cell; N] {
    let mut cells = [(ChartKind::Plane, AxisMode::Fixed, Machine::Xyz); N];
    let mut filled = 0;
    let mut i = 0;
    while i < claims.len() {
        let (chart, axis, machine, expect) = claims[i];
        if matches!(expect, Expect::Pass) {
            cells[filled] = (chart, axis, machine);
            filled += 1;
        }
        i += 1;
    }
    assert!(
        filled == N,
        "projection length differs from the passing claims"
    );
    cells
}

#[cfg(test)]
mod tests;
