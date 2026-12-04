//! Coverage of the original reachable stock after entry, before the tracker.

use super::{
    Material, Planner,
    poisson::{Component, Grid},
};

const COVERAGE_FLOOR_PERCENT: u64 = 90;

pub(super) struct Coverage {
    stock: Material,
    regions: Vec<Region>,
    owners: Vec<usize>,
}

struct Region {
    original: Component,
    use_default: bool,
}

impl Coverage {
    pub(super) fn new(grid: &Grid, stock: &Material) -> Self {
        let mut owners = vec![0; grid.centre_graph().0.len()];
        let regions = grid
            .components()
            .into_iter()
            .enumerate()
            .map(|(id, original)| {
                for &site in original.indices() {
                    owners[site] = id;
                }
                Region {
                    original,
                    use_default: false,
                }
            })
            .collect();
        Self {
            stock: stock.clone(),
            regions,
            owners,
        }
    }

    pub(super) fn uses_default(&self, component: &Component) -> bool {
        self.regions[self.owners[component.indices()[0]]].use_default
    }

    pub(super) fn below_floor(
        &mut self,
        grid: &mut Grid,
        component: &Component,
        stock: &Material,
        level_has_cut: bool,
    ) -> bool {
        let region = &mut self.regions[self.owners[component.indices()[0]]];
        let initial = grid.reachable_stock_cells(&region.original, &self.stock);
        let live = grid.reachable_stock_cells(&region.original, stock);
        // An entry can clear almost the entire region without a floor cut.
        // Still try the default in any stalled region of such a section.
        region.use_default = !level_has_cut || below_floor(initial, live);
        if region.use_default {
            grid.reset_visits(&region.original);
        }
        region.use_default
    }

    pub(super) fn wall_scope_below_floor(&self, planner: &Planner<'_>) -> bool {
        // Wall strips can remain when the centre lattice finds no active site.
        let reachable_stock_cells = |stock: &Material| {
            stock
                .residue_points()
                .filter(|&point| {
                    planner.field.exact_fit_at(point).is_none()
                        && planner.field.can_reach(point, planner.radius)
                })
                .count()
        };
        let live = reachable_stock_cells(&planner.material);
        live > 0 && below_floor(reachable_stock_cells(&self.stock), live)
    }
}

fn below_floor(initial: usize, live: usize) -> bool {
    initial.saturating_sub(live) as u64 * 100 < initial as u64 * COVERAGE_FLOOR_PERCENT
}
