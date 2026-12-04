//! Verify recovery proposals against the stock the schedule can reach.

use std::{cell::RefCell, rc::Rc};

use super::inventory::mark;
#[path = "arrival_stock.rs"]
mod trial_stock;
use trial_stock::{TrialStock, WallArrivalMemo};

use crate::{
    clearance::ClearedColumns,
    eval::{FinishStretch, SectionTravelStock, TravelDomain},
    section::{Level, MoveKind, PassFamily, PathPoint, Point},
};

use super::super::{
    Block, EPS, Join, Planner, Trial, continuous_cut,
    geometry::{distance, lerp},
    link::stock_route::{Router, Search},
    material::Material,
    motion::CutReplay,
};
use super::chart::Chart;

/// An outward withdrawal must clear the inflated capsule before feeding
/// around the blank. The exact exterior-face proof covers the cutter only.
fn exterior_departure(stock: &ClearedColumns, from: Point, to: Point) -> bool {
    let margin = super::super::LINK_MARGIN;
    stock.outside_blank(from, to)
        && stock.clear_height(to, to, margin) == f64::NEG_INFINITY
        && stock.clear_height(from, from, margin) != f64::NEG_INFINITY
}

pub(in super::super) struct PlanarTransfer {
    material: Material,
    intrinsic: Option<SectionTravelStock>,
    depth: f64,
    consumed: usize,
    band_margin: Option<f64>,
}

impl PlanarTransfer {
    pub(in super::super) fn new(
        level: &Level,
        frame: Option<crate::eval::Frame>,
    ) -> Result<Self, String> {
        // Additional radial budget for cutter diameter tolerance and runout.
        const TOOL_TOLERANCE_MM: f64 = 0.005;
        Ok(Self {
            material: Material::new(level, false)?,
            intrinsic: frame
                .map(|frame| SectionTravelStock::with_frame(level, frame))
                .transpose()?,
            depth: level.depth,
            consumed: 1,
            band_margin: std::env::var_os("S5_TRAVEL_BAND")
                .is_some_and(|value| value == "1")
                .then(|| {
                    crate::tolerance::band(&level.section, level.tool_radius) + TOOL_TOLERANCE_MM
                }),
        })
    }

    pub(in super::super) fn sync(&mut self, output: &[PathPoint]) {
        if let Some(stock) = &mut self.intrinsic {
            for i in self.consumed..output.len() {
                stock.stamp(output[i - 1], output[i]);
            }
            self.consumed = output.len().max(1);
            return;
        }
        for i in self.consumed..output.len() {
            let [a, b] = [output[i - 1], output[i]];
            if !b.kind.is_cut_pass() && !b.kind.is_entry() {
                continue;
            }
            let plane = self.depth + EPS;
            if a.z_chart_depth > plane && b.z_chart_depth > plane {
                continue;
            }
            let from = if a.z_chart_depth > plane {
                let fraction = (a.z_chart_depth - plane) / (a.z_chart_depth - b.z_chart_depth);
                lerp(a.xy(), b.xy(), fraction)
            } else {
                a.xy()
            };
            let count = (distance(from, b.xy()) / self.material.pitch)
                .ceil()
                .max(1.0) as usize;
            for i in 0..=count {
                self.material
                    .stamp(lerp(from, b.xy(), i as f64 / count as f64));
            }
        }
        // The raw schedule can retract a provisional travel-only suffix.
        self.consumed = output.len().max(1);
    }

    pub(in super::super) fn allows(&self, stock: &ClearedColumns, from: Point, to: Point) -> bool {
        !exterior_departure(stock, from, to)
            || match self.band_margin {
                // The scheduled columns retain any cell whose full area was
                // not proved clear. clear_height includes every touched cell.
                Some(margin) => stock.clear_height(from, to, margin) <= self.depth,
                None => self.intrinsic.as_ref().map_or_else(
                    || {
                        self.material.clear_capsule(
                            from,
                            to,
                            self.material.radius * (1.0 + 1.0 / 120.0),
                        )
                    },
                    |section| section.clear(from, to),
                ),
            }
    }
}

#[derive(Clone)]
pub(in super::super) struct Replay {
    chart: Chart,
    depth: f64,
    wall_retry: bool,
    wall_arrival_memo: RefCell<WallArrivalMemo>,
    stock: Option<ClearedColumns>,
    section: Option<CutReplay>,
    travel: SectionTravelStock,
    routes: Option<Routes>,
    consumed: usize,
    entries: Vec<std::ops::Range<usize>>,
    bite_level: Option<Rc<Level>>,
    bite_trial: bool,
    continuous: Option<continuous_cut::Stock>,
}

impl Replay {
    pub(super) fn new(
        level: &Level,
        stock: Option<&ClearedColumns>,
        chart: Chart,
        wall_retry: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            chart,
            depth: level.depth,
            wall_retry,
            wall_arrival_memo: RefCell::default(),
            stock: stock.cloned(),
            section: (stock.is_some() || super::bites::enabled())
                .then(|| CutReplay::new(level, None))
                .transpose()?,
            travel: SectionTravelStock::new(level, &level.before_path)?,
            routes: stock.map(|_| Routes {
                domain: Rc::new(TravelDomain::new(&level.section, level.tool_radius)),
                router: RefCell::default(),
                radius: level.tool_radius,
            }),
            consumed: 1,
            entries: Vec::new(),
            bite_level: super::bites::enabled().then(|| Rc::new(level.clone())),
            bite_trial: false,
            continuous: None,
        })
    }

    /// Set up the alternate certificate before planning its first pass.
    /// The caller keeps the ordinary scout as the fallback for this level.
    pub(super) fn begin_bite_trial(&mut self) -> Option<()> {
        let level = self.bite_level.as_ref()?;
        let frame = self.chart.certificate_frame();
        let section = CutReplay::new(level, Some(frame)).ok()?;
        let travel = SectionTravelStock::with_frame(level, frame).ok()?;
        self.section = Some(section);
        self.travel = travel;
        self.continuous = Some(continuous_cut::Stock::new(level));
        self.bite_trial = true;
        Some(())
    }

    pub(super) fn inline_state(
        &mut self,
        path: &[PathPoint],
    ) -> Option<(
        &ClearedColumns,
        &CutReplay,
        &SectionTravelStock,
        &TravelDomain,
        f64,
        Chart,
    )> {
        self.stock.as_ref()?;
        self.sync(path);
        let routes = self.routes.as_ref()?;
        Some((
            self.stock.as_ref()?,
            self.section.as_ref()?,
            &self.travel,
            &routes.domain,
            routes.radius,
            self.chart,
        ))
    }

    pub(super) fn bite_state(&mut self, path: &[PathPoint]) -> Option<super::bites::Stock> {
        self.sync(path);
        self.bite_level.as_ref()?;
        let chart = self.chart;
        Some(super::bites::Stock::new(
            move |point| chart.world(point),
            self.section.clone()?,
            self.bite_continuous()?,
            self.stock.clone(),
            self.routes.as_ref().map(|routes| routes.domain.clone()),
            self.depth,
        ))
    }

    pub(super) fn bite_continuous(&self) -> Option<continuous_cut::Stock> {
        self.continuous.clone()
    }

    /// Check the actual emitted motion after the first bite, for callers
    /// that change a tentative contour's cut/air classification.
    pub(super) fn certify_continuous_path(
        &self,
        planner: &Planner<'_>,
    ) -> Result<(), continuous_cut::Refusal> {
        let Some(level) = &self.bite_level else {
            return Ok(());
        };
        let Some(first) = planner.bite_receipts.first() else {
            return Ok(());
        };
        let allowance: std::collections::HashSet<_> = planner
            .finish_stretches
            .iter()
            .map(|span| (span.from.map(f64::to_bits), span.to.map(f64::to_bits)))
            .collect();
        let mut stock = continuous_cut::Stock::new(level);
        for (i, pair) in planner.path.windows(2).enumerate() {
            let [from, to] = [pair[0], pair[1]].map(|p| self.chart.world_pose(p));
            if i >= first.source_chord && to.kind.is_cut_pass() {
                let key = (
                    pair[0].xy().map(f64::to_bits),
                    pair[1].xy().map(f64::to_bits),
                );
                let scale = if allowance.contains(&key) { 1.25 } else { 1.10 };
                stock.certify_chord(from.xy(), to.xy(), planner.aim * scale)?;
            }
            stock.stamp(from, to);
        }
        Ok(())
    }

    pub(super) fn bite_verification(
        &self,
        planner: &Planner<'_>,
    ) -> Option<crate::eval::Verification> {
        let level = self.bite_level.as_ref()?;
        let path: Vec<_> = planner
            .path
            .iter()
            .map(|&p| self.chart.world_pose(p))
            .collect();
        let factor = level.tool_radius / planner.radius;
        let finish: Vec<_> = planner
            .finish_stretches
            .iter()
            .map(|stretch| FinishStretch {
                from: self.chart.world(stretch.from),
                to: self.chart.world(stretch.to),
                length_mm: stretch.length_mm * factor,
            })
            .collect();
        crate::eval::evaluate_tagged_after(
            level,
            &path,
            &finish,
            planner.finish_mm * factor,
            &planner.pass_tags,
            &planner.lead_tags,
            &planner.path_exceptions,
        )
        .ok()
        .map(|(_, verification)| verification)
    }

    pub(super) fn sync(&mut self, path: &[PathPoint]) {
        if self.consumed < path.len() {
            self.wall_arrival_memo.get_mut().clear();
        }
        for i in self.consumed..path.len() {
            let [a, b] = [path[i - 1], path[i]].map(|p| self.chart.world_pose(p));
            self.travel.stamp(a, b);
            if let Some(continuous) = &mut self.continuous {
                continuous.stamp(a, b);
            }
            if b.kind.is_cut_pass() {
                if let Some(stock) = &mut self.stock {
                    stock.stamp(a, b);
                }
                if let Some(section) = &mut self.section {
                    let _ = section.sweep(a.xy(), b.xy(), false, false);
                }
            } else if let Some(entry) = self.entries.iter().find(|entry| entry.contains(&i)) {
                if let Some(stock) = &mut self.stock {
                    stock.stamp(a, b);
                    if i + 1 == entry.end {
                        let endpoint = PathPoint {
                            kind: MoveKind::Cut,
                            ..b
                        };
                        stock.stamp(endpoint, endpoint);
                    }
                }
                if let Some(section) = &mut self.section {
                    section.stamp_entry(a, b, self.depth);
                }
            }
        }
        self.consumed = self.consumed.max(path.len());
    }
}

pub(super) fn record_entry(planner: &mut Planner<'_>, first: usize) {
    if let Some(replay) = &mut planner.closed_arrivals {
        replay.entries.push(first..planner.path.len());
    }
}

pub(super) fn clear_link(planner: &mut Planner<'_>, from: Point, to: Point) -> bool {
    let Some(replay) = &mut planner.closed_arrivals else {
        return true;
    };
    replay.sync(&planner.path);
    let [from, to] = [from, to].map(|point| replay.chart.world(point));
    replay.travel.clear(from, to)
        && replay
            .stock
            .as_ref()
            .is_none_or(|stock| stock.clear_link(from, to, replay.depth))
}

pub(super) struct SplitLoad {
    chart: Chart,
    section: CutReplay,
}

impl SplitLoad {
    pub(super) fn chord(&mut self, a: Point, b: Point, allowance: bool) -> Result<(), Block> {
        self.section
            .sweep(self.chart.world(a), self.chart.world(b), true, allowance)
            .map_err(|_| Block {
                at: b,
                reason: "split chord exceeds climb or engagement in the posted section chart",
            })
    }
}

pub(super) fn split_load(planner: &mut Planner<'_>) -> Option<SplitLoad> {
    let replay = planner.closed_arrivals.as_mut()?;
    replay.sync(&planner.path);
    Some(SplitLoad {
        chart: replay.chart,
        section: replay.section.clone()?,
    })
}

/// A tentative stay-down replacement may remove one trailing retract.
/// The retract stamps no stock, so only the replay cursor needs rewinding.
pub(super) fn rewind_trailing_travel(planner: &mut Planner<'_>) {
    if let Some(replay) = &mut planner.closed_arrivals {
        replay.consumed = replay.consumed.min(planner.path.len());
        replay.wall_arrival_memo.get_mut().clear();
    }
}

pub(super) struct SectionTravel {
    chart: Chart,
    depth: f64,
    stock: SectionTravelStock,
}

impl SectionTravel {
    pub(super) fn clear(&self, from: Point, to: Point) -> bool {
        self.stock
            .clear(self.chart.world(from), self.chart.world(to))
    }

    pub(super) fn stamp(&mut self, from: Point, to: Point) {
        let pose = |point| {
            let [x, y] = self.chart.world(point);
            PathPoint {
                x,
                y,
                z_chart_depth: self.depth,
                kind: MoveKind::Cut,
            }
        };
        self.stock.stamp(pose(from), pose(to));
    }
}

fn section_travel(planner: &mut Planner<'_>, unposted_only: bool) -> Option<SectionTravel> {
    let replay = planner.closed_arrivals.as_mut()?;
    if unposted_only && replay.stock.is_some() {
        return None;
    }
    replay.sync(&planner.path);
    Some(SectionTravel {
        chart: replay.chart,
        depth: replay.depth,
        stock: replay.travel.clone(),
    })
}

pub(super) fn unposted_travel(planner: &mut Planner<'_>) -> Option<SectionTravel> {
    section_travel(planner, true)
}

/// The section raster follows the emitted prefix, including the cuts on
/// this run. Keep a chord fed if that raster cannot clear it as travel.
pub(super) fn certify_wall_travel(planner: &mut Planner<'_>, trial: &mut Trial) {
    // Later cuts cannot change an earlier travel verdict. Only replay
    // the prefix ending at the last chord still marked as travel.
    let Some(last_clear) = trial.clear_chords.iter().rposition(|&clear| clear) else {
        return;
    };
    let Some(mut travel) = section_travel(planner, false) else {
        return;
    };
    let band = crate::tolerance::band(&planner.level.section, planner.radius);
    let wall_contact = |a, b| {
        planner
            .field
            .legal_wall(a, b, planner.radius, band, planner.field.legal(a, b))
    };
    let mut wall_replay = planner.closed_arrivals.as_ref().and_then(|replay| {
        let domain = &replay.routes.as_ref()?.domain;
        let first = trial.wall_contour_start?;
        let needs_check = trial
            .chain
            .windows(2)
            .zip(&trial.clear_chords)
            .enumerate()
            .skip(first)
            .any(|(_, (pair, &clear))| {
                let [a, b] = [pair[0], pair[1]];
                clear
                    && !domain.legal(replay.chart.world(a), replay.chart.world(b))
                    && wall_contact(a, b)
            });
        needs_check.then_some(())?;
        Some((
            TrialStock::wall(replay.stock.as_ref()?, &replay.wall_arrival_memo),
            replay.section.clone()?,
            domain,
            replay.depth,
            replay.chart,
            first,
        ))
    });
    for (index, (pair, clear)) in trial
        .chain
        .windows(2)
        .zip(&mut trial.clear_chords)
        .take(last_clear + 1)
        .enumerate()
    {
        let [a, b] = [pair[0], pair[1]];
        *clear = *clear && travel.clear(a, b);
        if let Some((stock, section, domain, depth, chart, first)) = &mut wall_replay {
            let [from, to] = [a, b].map(|point| {
                chart.world_pose(PathPoint {
                    x: point[0],
                    y: point[1],
                    z_chart_depth: planner.level.depth,
                    kind: MoveKind::Cut,
                })
            });
            let [aw, bw] = [from.xy(), to.xy()];
            // A wall contact that cannot serve as travel can keep its
            // original chord only if it certifies as ordinary cutting.
            let cut = *clear
                && index >= *first
                && !domain.legal(aw, bw)
                && wall_contact(a, b)
                && !stock.clear_wall_arrival(bw, *depth)
                && section
                    .committed_climb(stock.get(), aw, bw, *depth, false)
                    .is_ok()
                && section.sweep(aw, bw, true, false).is_ok();
            if cut {
                *clear = false;
                let count = (distance(a, b) / trial.material.pitch).ceil().max(1.0) as usize;
                for station in 0..=count {
                    trial
                        .material
                        .stamp(lerp(a, b, station as f64 / count as f64));
                }
            }
            if !*clear {
                stock.stamp(from, to);
                if !cut {
                    let _ = section.sweep(aw, bw, false, false);
                }
            }
        }
        if !*clear {
            travel.stamp(a, b);
        }
    }
}

struct Routes {
    domain: Rc<TravelDomain>,
    router: RefCell<Router>,
    radius: f64,
}

impl Clone for Routes {
    fn clone(&self) -> Self {
        Self {
            domain: self.domain.clone(),
            router: RefCell::default(),
            radius: self.radius,
        }
    }
}

fn check_approach(
    replay: &Replay,
    stock: &ClearedColumns,
    current: Option<Point>,
    start: Point,
    trial: &mut Trial,
) -> bool {
    let Some(routes) = &replay.routes else {
        return false;
    };
    let world = |p| replay.chart.world(p);
    let clear = |a, b| {
        let [a, b] = [world(a), world(b)];
        routes.domain.legal(a, b)
            && stock.clear_link(a, b, replay.depth)
            && replay.travel.clear(a, b)
    };
    let clear_route = |from, via: &[Point], to| {
        std::iter::once(from)
            .chain(via.iter().copied())
            .zip(via.iter().copied().chain([to]))
            .all(|(a, b)| a == b || clear(a, b))
    };
    if let Some(from) = current {
        if from == start {
            trial.join = Join::Continue;
            trial.return_link.clear();
            return true;
        }
        if matches!(trial.join, Join::Down | Join::ClearRapid)
            && clear_route(from, &trial.return_link, start)
        {
            mark("arrival.previous_route");
            return true;
        }
        if clear(from, start) {
            trial.join = Join::Down;
            trial.return_link.clear();
            mark("arrival.direct_route");
            return true;
        }
        // The lattice uses the physical inflated capsule. Recheck the
        // complete proposed route against the independent section replay.
        if clear(from, from) && clear(start, start) {
            match routes.router.borrow_mut().search(
                stock,
                &routes.domain,
                world(from),
                world(start),
                replay.depth,
                routes.radius,
            ) {
                Search::Found(mut route) => {
                    route.pop();
                    let local = route
                        .into_iter()
                        .map(|p| replay.chart.local(p))
                        .collect::<Vec<_>>();
                    if clear_route(from, &local, start) {
                        trial.join = Join::Down;
                        trial.return_link = local;
                        mark("arrival.lattice_route");
                        return true;
                    }
                }
                Search::Budget => mark("arrival.route_budget"),
                Search::Blocked(_) | Search::Disconnected => {}
            }
        }
    }

    let landing = match trial.join {
        Join::Lift(Some(landing)) => landing,
        _ => start,
    };
    if (landing == start || clear(landing, start))
        && stock.clear_arrival(world(landing), replay.depth)
    {
        trial.join = Join::Lift((landing != start).then_some(landing));
        trial.return_link.clear();
        return true;
    }
    false
}

pub(super) fn check_continuous_trial(
    planner: &mut Planner<'_>,
    trial: &Trial,
) -> Result<(), Block> {
    if planner.bite_receipts.is_empty() {
        return Ok(());
    }
    let air = planner.contour_air(trial);
    let rest_wall =
        trial.shape == super::super::Shape::Spiral && trial.wall_contour_start.is_some();
    let Some(replay) = &mut planner.closed_arrivals else {
        return Ok(());
    };
    replay.sync(&planner.path);
    let Some(mut stock) = replay.bite_continuous() else {
        return Ok(());
    };
    let chart = replay.chart;
    let depth = replay.depth;
    for (i, pair) in trial.chain.windows(2).enumerate() {
        if trial.clear_chords.get(i) == Some(&true)
            || air
                .iter()
                .any(|&(first, last, _)| (first..last).contains(&i))
            || (rest_wall && planner.pocket_link_clear(pair[0], pair[1]))
        {
            continue;
        }
        let [a, b] = [pair[0], pair[1]].map(|p| chart.world(p));
        let finishing = trial
            .finish
            .iter()
            .any(|span| (span.from, span.to) == (pair[0], pair[1]));
        let ceiling = planner.aim * if finishing { 1.25 } else { 1.10 };
        if let Err(refusal) = stock.certify_chord(a, b, ceiling) {
            mark("arrival.continuous_cut_refused");
            return Err(Block {
                at: chart.local(refusal.at()),
                reason: refusal.reason(),
            });
        }
        let pose = |[x, y]: Point| PathPoint {
            x,
            y,
            z_chart_depth: depth,
            kind: MoveKind::Cut,
        };
        stock.stamp(pose(a), pose(b));
    }
    Ok(())
}

pub(super) fn check(planner: &mut Planner<'_>, trial: &mut Trial) -> Result<(), Block> {
    check_continuous_trial(planner, trial)?;
    let Some(replay) = &mut planner.closed_arrivals else {
        return Ok(());
    };
    if replay.stock.is_none() {
        return Ok(());
    }
    replay.sync(&planner.path);
    let (Some(stock), Some(section)) = (&replay.stock, &replay.section) else {
        return Ok(());
    };
    mark("arrival.posted_pass");
    let start = trial.lead.first().copied().unwrap_or(trial.chain[0]);
    let world = |[x, y]: Point| {
        replay.chart.world_pose(PathPoint {
            x,
            y,
            z_chart_depth: planner.level.depth,
            kind: MoveKind::Cut,
        })
    };
    let current = planner
        .path
        .last()
        .filter(|p| (p.z_chart_depth - planner.level.depth).abs() <= EPS)
        .map(|p| p.xy());
    if !check_approach(replay, stock, current, start, trial) {
        mark("arrival.posted_pass_no_arrival");
        return Err(Block {
            at: start,
            reason: "pass has no axial arrival on scheduled stock",
        });
    }
    let mut section = section.clone();
    // Section stock includes the projected entry sweep. The chronological
    // sweep can leave material inside that footprint at the cutting floor.
    let check_air = (trial.spiral || (replay.bite_trial && trial.wall_contour_start.is_some()))
        && trial.clear_chords.contains(&true);
    let mut wall_stock = check_air.then(|| TrialStock::new(stock));
    if let Some(stock) = &mut wall_stock {
        for pair in trial.lead.windows(2) {
            let [a, b] = [pair[0], pair[1]].map(world);
            stock.stamp(a, b);
        }
    }
    for (index, pair) in trial.chain.windows(2).enumerate() {
        let [a, b] = [pair[0], pair[1]].map(world);
        // The scheduler certifies transfers separately. They do not stamp
        // stock ahead of the next loaded chord.
        if (trial.wall_contour_start.is_some() || check_air)
            && trial.clear_chords.get(index) == Some(&true)
        {
            if wall_stock.as_mut().is_some_and(|stock| {
                let stock = stock.get();
                !stock.clear_link(a.xy(), b.xy(), replay.depth)
                    && !stock.clear_arrival(b.xy(), replay.depth)
            }) {
                return Err(Block {
                    at: pair[1],
                    reason: "front air span has no scheduled transfer to its cut station",
                });
            }
            continue;
        }
        let finishing = trial
            .finish
            .iter()
            .any(|span| span.from == pair[0] && span.to == pair[1]);
        if section.sweep(a.xy(), b.xy(), true, finishing).is_err() {
            mark("arrival.posted_pass_load_refused");
            return Err(Block {
                at: pair[1],
                reason: "pass exceeds climb or engagement in the posted section chart",
            });
        }
        if let Some(stock) = &mut wall_stock {
            stock.stamp(a, b);
        }
    }
    mark("arrival.posted_pass_accepted");
    Ok(())
}

/// Check the emitted wall approach and each subsequent chord in schedule order.
pub(super) fn check_wall(planner: &mut Planner<'_>, trial: &mut Trial) -> Result<(), Block> {
    let Some(start) = trial.lead.first().or_else(|| trial.chain.first()).copied() else {
        return Err(Block {
            at: planner.field.origin,
            reason: "wall recovery has no usable chord",
        });
    };
    if !wall_retry(planner) {
        return check(planner, trial);
    }
    check_continuous_trial(planner, trial)?;
    let air = planner.contour_air(trial);
    let Some(replay) = &mut planner.closed_arrivals else {
        return Ok(());
    };
    replay.sync(&planner.path);
    let (Some(stock), Some(section)) = (&replay.stock, &replay.section) else {
        return Ok(());
    };
    mark("arrival.wall_run");
    let world = |point| replay.chart.world(point);
    let depth = replay.depth;
    let current = planner
        .path
        .last()
        .filter(|p| (p.z_chart_depth - planner.level.depth).abs() <= EPS)
        .map(|p| p.xy());
    if !check_approach(replay, stock, current, start, trial) {
        mark("arrival.wall_run_no_arrival");
        return Err(Block {
            at: start,
            reason: "wall recovery has no arrival on scheduled stock",
        });
    }
    let mut stock = TrialStock::new(stock);
    let mut section = section.clone();
    let chords = trial.lead.windows(2).map(|chord| (chord, false)).chain(
        trial.chain.windows(2).enumerate().map(|(i, chord)| {
            (
                chord,
                air.iter()
                    .any(|&(first, last, _)| (first..last).contains(&i)),
            )
        }),
    );
    for (chord, clear) in chords {
        let [a, b] = [world(chord[0]), world(chord[1])];
        if clear {
            let stock = stock.get();
            if !stock.clear_link(a, b, depth) && !stock.clear_arrival(b, depth) {
                mark("arrival.wall_run_no_transfer");
                return Err(Block {
                    at: chord[1],
                    reason: "wall recovery air span has no transfer or axial arrival on scheduled stock",
                });
            }
            continue;
        }
        let finishing = trial
            .finish
            .iter()
            .any(|span| span.from == chord[0] && span.to == chord[1]);
        if super::wedge::certify_floor_chord(&mut section, a, b, finishing).is_err() {
            if section
                .committed_climb(stock.get(), a, b, depth, finishing)
                .is_err()
            {
                mark("arrival.wall_run_load_refused");
                return Err(Block {
                    at: chord[1],
                    reason: "wall recovery exceeds climb or engagement on scheduled stock",
                });
            }
            let _ = section.sweep(a, b, false, finishing);
        }
        let pose = |[x, y]: Point| PathPoint {
            x,
            y,
            z_chart_depth: depth,
            kind: MoveKind::Cut,
        };
        stock.stamp(pose(a), pose(b));
    }
    mark("arrival.wall_run_accepted");
    Ok(())
}

pub(super) fn has_schedule(planner: &Planner<'_>) -> bool {
    planner
        .closed_arrivals
        .as_ref()
        .is_some_and(|replay| replay.stock.is_some())
}

pub(super) fn wall_retry(planner: &Planner<'_>) -> bool {
    planner
        .closed_arrivals
        .as_ref()
        .is_some_and(|r| r.wall_retry)
}

/// The unscheduled planner lacks the world-section load replay above. Test a
/// chosen peel and its finishing records in the independent chart first.
pub(super) fn planar_load(planner: &Planner<'_>, trial: &Trial) -> Result<(), Block> {
    if has_schedule(planner) {
        return Ok(());
    }
    let Some(&start) = trial.chain.first() else {
        return Ok(());
    };
    super::crossings::in_world(|level, chart| {
        mark("arrival.planar_pass");
        let mut draft = planner.clone();
        draft.profile = Default::default();
        draft.commit_as(trial.clone(), PassFamily::CornerPeel);
        let path: Vec<_> = draft.path.iter().map(|&p| chart.world_pose(p)).collect();
        let finish: Vec<_> = draft.finish_stretches.iter().map(|span| {
            let [from, to] = [span.from, span.to].map(|point| chart.world(point));
            FinishStretch { from, to, length_mm: distance(from, to) }
        }).collect();
        let at = trial.chain.last().copied().unwrap_or(start);
        let (_, verification) = crate::eval::evaluate_tagged_after(
            level,
            &path,
            &finish,
            finish.iter().map(|span| span.length_mm).sum(),
            &draft.pass_tags,
            &draft.lead_tags,
            &draft.path_exceptions,
        ).map_err(|_| Block {
            at,
            reason: "terminal peel cannot be replayed in the independent section chart",
        })?;
        if verification.non_climb_mm > 0.0 {
            return Err(Block {
                at,
                reason: "terminal peel has left-side stock in the independent section chart",
            });
        }
        if verification.over_normal_unrecorded_mm > 0.0
            || verification.over_finishing_limit_mm > 0.0
            || verification.unmatched_finish_stretches > 0
            || !verification.finish_budget_ok
        {
            return Err(Block {
                at,
                reason: "terminal peel exceeds its recorded allowance in the independent section chart",
            });
        }
        mark("arrival.planar_pass_accepted");
        Ok(())
    })
    .unwrap_or(Ok(()))
}
