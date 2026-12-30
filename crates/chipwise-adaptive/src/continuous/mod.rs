//! Continuous roughing in a physical cutting chart.
//!
//! Distance contours supply orientation and topology only. The trajectory
//! consumes incoming stock in order, measuring the radial position of every
//! newly swept cell relative to the *directed* cutter chord.
use super::*;
use bitmap::Trial;

mod advance;
mod join;

// Spacing of the initial station mesh. A radius subtends about 2.4°
// per step. Straight, engaged spans are extended during the march.
const STATIONS_PER_RADIUS: f64 = 24.;
// Leave room for the chord clearance check when advancing onto a wall.
const WALL_STOP: f64 = WALL_MARGIN + 0.0015;

struct FrontChoice {
    guide: Guide,
    start: usize,
    carry: Option<P>,
}

/// Score a complete level transition, with the start included. Leg i
/// joins points i and i+1. Only legs within the supplied range travel at
/// link feed. Score the whole proposal to keep the rates through the seams.
pub type TransitCost<'a> = dyn Fn(&[P], std::ops::Range<usize>) -> f64 + 'a;

struct Control<'a> {
    cancelled: &'a dyn Fn() -> bool,
    seconds: &'a TransitCost<'a>,
}

impl Control<'_> {
    fn check(&self) -> Result<(), String> {
        if (self.cancelled)() {
            return Err("Continuous roughing cancelled.".into());
        }
        Ok(())
    }
}

/// The advancing edge of a one-sided climb cut ends at the cutter centreline.
/// Use the same bound when resolving the recipe and when planning a level
/// directly. Opening ramps have their own motion and engagement.
pub fn continuous_width(radius: f64, requested: f64) -> f64 {
    requested.min(radius)
}

/// Plan climb cuts on incoming level material in a held-axis chart.
/// The engagement envelope for each directed cutting chord is the smaller
/// of width of cut and radius. Opening orbits are separate ramp moves.
/// Residual area is measured from the actual swept cells, including material
/// too narrow to enter. Cancellation discards all trial motion.
/// See [TransitCost] for the directed transition and travel convention.
pub fn plan_continuous(
    input: &Input,
    cancelled: &dyn Fn() -> bool,
    seconds: &TransitCost<'_>,
) -> Result<Output, String> {
    plan_with_entry_error(input, 0., cancelled, seconds)
}

/// As [plan_continuous], reserving a maximum tool-centre error in mm
/// for a circular entry's downstream linearization and rounding. Leave
/// that fringe in the provisional material for all following cuts.
pub fn plan_with_entry_error(
    input: &Input,
    entry_error: f64,
    cancelled: &dyn Fn() -> bool,
    seconds: &TransitCost<'_>,
) -> Result<Output, String> {
    plan_from_opening(input, entry_error, None, cancelled, seconds)
}

/// As [plan_with_entry_error], with an optional first descent site in chart
/// millimetres. Choose the nearest front and require an unloaded straight
/// approach from the site to its first pass. No provisional cell is removed
/// by the approach. The caller still has to check the assembly in 3D, from
/// above the stock through the first bite, before accepting the proposal.
pub fn plan_from_opening(
    input: &Input,
    entry_error: f64,
    opening: Option<P>,
    cancelled: &dyn Fn() -> bool,
    seconds: &TransitCost<'_>,
) -> Result<Output, String> {
    if opening.is_some_and(|xy| !xy.into_iter().all(f64::is_finite)) {
        return Err("The opening must have finite coordinates.".into());
    }
    if !(entry_error.is_finite() && entry_error >= 0.) {
        return Err("Invalid circular entry error budget.".into());
    }
    let control = Control { cancelled, seconds };
    control.check()?;
    let positive = |x: f64| x > 0. && x.is_finite();
    if !positive(input.radius)
        || !positive(input.width_of_cut)
        || input.width_of_cut > 2. * input.radius
        || !positive(2. * input.radius)
        || [input.min_clearing_width, input.link_clearance]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || v < 0.)
        || input.cell.is_some_and(|c| !positive(c))
        || input
            .domain
            .iter()
            .chain(&input.material)
            .any(|ring| ring.len() < 3 || ring.iter().flatten().any(|x| !x.is_finite()))
    {
        return Err("Continuous roughing requires finite regions, a positive radius and a width within the tool diameter.".into());
    }
    let Some(window) = window(input) else {
        return Ok(Output::default());
    };
    // Distance fields, the route search and the trial all scale with the
    // same coarse grid. Decline an oversized window before allocating it.
    const MAX_NODES: usize = 16 * 1024 * 1024;
    if !positive(window.cg)
        || window.cg >= input.radius
        || window.cw.saturating_mul(window.ch) > MAX_NODES
        || !window.origin.iter().all(|x| x.is_finite())
    {
        return Err("Continuous roughing needs a resolvable level within its grid budget. Use a larger cutter or a smaller machining boundary.".into());
    }
    // A neck too thin for the minimum round orbit can connect two
    // chambers geometrically without giving a cutting front access to
    // both. Keep their independent entry candidates until stock proves
    // them unnecessary. The orbit builder still checks actual fit.
    let guide_width = input.min_clearing_width.unwrap_or(0.);
    let entry_width = guide_width.max(2. * MIN_ORBIT * input.radius);
    let mut planner = prepare(input, window, entry_width);
    control.check()?;
    if let Some(site) = opening {
        let [x, y] = planner.coarse(site);
        if !(0. ..planner.cw as f64).contains(&x) || !(0. ..planner.ch as f64).contains(&y) {
            return Err("The opening lies outside this level.".into());
        }
    }
    planner.label_components();
    // Once entry components are fixed, an advancing front needs only
    // legal chords, bounded engagement and the caller's width policy.
    if guide_width < entry_width {
        planner.domain.set_opening(0.5 * guide_width / planner.cg);
    }
    planner.flow(&control, entry_error, opening)?;
    control.check()?;
    planner.out.left_area = planner.material.count() as f64 * planner.c * planner.c;
    Ok(planner.out)
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn offset(p: P, u: P, d: f64) -> P {
    [p[0] + d * u[0], p[1] + d * u[1]]
}

impl Planner {
    fn legal(&self, a: P, b: P) -> bool {
        self.domain.contains_chord(
            self.coarse(a),
            self.coarse(b),
            WALL_MARGIN / self.cg,
            0.001 / self.cg,
        )
    }

    fn tip(&self) -> Option<P> {
        self.out.motions.last()?.points.last().copied()
    }

    /// Near the reach limit, the centre of a coarse block can lie beyond
    /// the cutter even though stock along its inner edge is still reachable.
    /// Only the guide uses this test. The sweep always sees all live cells.
    fn guides_stock(&self, reach: &Field, i: usize, j: usize) -> bool {
        let room = (self.r / self.cg) as f32 - reach.at(i, j);
        if room >= 1. {
            return true;
        }
        // A straight wall can fall between legal nodes. Allow one grid
        // diagonal to reach a node inside the wall margin and the offset
        // from the block centre to a fine cell centre (at most 3/8 of a
        // diagonal). This is a search band, not a certificate of reach.
        if room < -2. || !self.material.block_any(i, j, COARSE) {
            return false;
        }
        // Probe back towards the domain along the distance gradient.
        // The gradient only proposes a centre. Require enough room there
        // to cover the fine cell's inscribed disc rather than grazing it.
        let gradient = unit([
            f64::from(reach.at((i + 1).min(self.cw - 1), j) - reach.at(i.saturating_sub(1), j)),
            f64::from(reach.at(i, (j + 1).min(self.ch - 1)) - reach.at(i, j.saturating_sub(1))),
        ]);
        let first = [i * COARSE, j * COARSE];
        for y in first[1]..first[1] + COARSE {
            for x in first[0]..first[0] + COARSE {
                if !self.material.block_any(x, y, 1) {
                    continue;
                }
                let point = [
                    (x as f64 + 0.5) / COARSE as f64,
                    (y as f64 + 0.5) / COARSE as f64,
                ];
                let centre = offset(point, gradient, -(self.r - self.c * 0.5) / self.cg);
                if reach.sample(point) <= (self.r - self.c) / self.cg
                    || self.domain.clearance(centre) * self.cg >= WALL_STOP
                {
                    return true;
                }
            }
        }
        false
    }

    // Start on the longest front. Otherwise prefer the next revolution of
    // the cut in progress, then the closest legal start. Stable contour
    // order breaks equal distances.
    fn next_front(
        &self,
        dm: &Field,
        front: &guide::Front,
        tip: Option<P>,
        opening: Option<P>,
    ) -> Option<FrontChoice> {
        let (cost, start, guide) = guide::contours(dm, front, |i, j| {
            self.guide_valid(i, j) && !self.blocked[j * self.cw + i]
        })
        .into_iter()
        .filter_map(|g| {
            let len = guide::length(&g.points, g.closed) * self.cg;
            if len < self.cg * 2. {
                return None;
            }
            let g = guide::smooth(&g, (self.r / 8.).max(self.cg * 2.) / self.cg);
            let (start, d) = match tip.or(opening) {
                None => (0, -len),
                Some(p) if g.closed => {
                    let (start, d) = g
                        .points
                        .iter()
                        .enumerate()
                        .map(|(i, &q)| (i, dist(p, self.world(q))))
                        .min_by(|a, b| a.1.total_cmp(&b.1))?;
                    (
                        start,
                        if tip.is_some() && d < self.w + self.standoff + self.cg * 2. {
                            -1.
                        } else {
                            d
                        },
                    )
                }
                Some(p) => (0, dist(p, self.world(g.points[0]))),
            };
            // An opening grants no carry from a previous cut. Compare
            // actual distances between fronts with an unloaded approach.
            if tip.is_none()
                && let Some(site) = opening
                && !self.approach_clear(site, self.world(g.points[start]))
            {
                return None;
            }
            Some((d, start, g))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let carry = if guide.closed && cost < 0. { tip } else { None };
        Some(FrontChoice {
            guide,
            start,
            carry,
        })
    }

    /// A nominally clear first point may graze a vertical wall. Give
    /// the host a short approach at cutting feed. Use the same domain
    /// and engagement model as the pass itself, and require no change to
    /// the scheduled cells so later engagement calculations still apply.
    fn lead_ins(&self, stock: &Bitmap, motion: &mut Motion) {
        let [a, b, ..] = motion.points.as_slice() else {
            return;
        };
        let back = unit(sub(*a, *b));
        let side = [back[1], -back[0]];
        let radius = self.r / self.c;
        let end = self.fine(*a);
        let station = self.r / STATIONS_PER_RADIUS;
        for distance in [
            station,
            self.wall_clearance.min(self.r),
            (2. * self.wall_clearance).min(self.r),
        ] {
            if distance <= 0. {
                continue;
            }
            // Reverse tangent first, then turn towards either side of
            // it. Every direction still progresses along the first cut.
            for slope in [0., 1., -1., 2., -2.] {
                let direction = unit(offset(back, side, slope));
                let site = offset(*a, direction, distance);
                if site != *a
                    && !motion.lead_ins.contains(&site)
                    && self.legal(site, *a)
                    && stock.contact(self.fine(site), end, radius).cells == 0
                {
                    motion.lead_ins.push(site);
                }
            }
        }
    }

    fn approach_clear(&self, site: P, first: P) -> bool {
        // Air in a pilot can be outside the stock-constrained cut domain.
        self.material
            .contact(self.fine(site), self.fine(first), self.r / self.c)
            .cells
            == 0
    }

    fn open_front(
        &mut self,
        mut entry: Motion,
        error: f64,
        tip: Option<P>,
        trial: &mut Trial,
        dirty: &mut Option<[usize; 4]>,
    ) -> Result<(), String> {
        // A legal chord alone says nothing about the arc outside it.
        // Require the entire centre disc, including its wall margin. This
        // also covers any inscribed chords used downstream.
        entry.circle = entry.circle.filter(|circle| {
            let p = self.coarse(circle.centre);
            error < circle.radius
                && circle.radius + error <= self.r
                && self.domain.contains_chord(
                    p,
                    p,
                    (circle.radius + error + WALL_MARGIN) / self.cg,
                    0.001 / self.cg,
                )
        });
        // Credit only removal common to both alternatives. The complete
        // lap sweeps a disc of radius R + orbit. A tool-centre deviation
        // <= error still clears the disc of radius R + orbit - error as
        // the inset cutter reaches the centre. The chord sweep of that
        // inset cutter lies inside this disc and the checked fallback.
        let orbit = &entry.points;
        if !orbit.windows(2).all(|ab| self.legal(ab[0], ab[1])) {
            return Err("Continuous roughing entry does not fit the cutting region.".into());
        }
        let mut sweep = |radius: f64| {
            orbit
                .windows(2)
                .map(|ab| {
                    trial
                        .sweep(self.fine(ab[0]), self.fine(ab[1]), radius / self.c)
                        .cells
                })
                .sum::<u64>()
        };
        // The only stock in reach may be in the reserved fringe. A
        // zero-cell trial changed nothing, so the checked chords can
        // still open this front without losing the earlier prefix.
        if entry.circle.is_some() && sweep(self.r - error) == 0 {
            entry.circle = None;
        }
        if entry.circle.is_none() && sweep(self.r) == 0 {
            return Err("Continuous roughing could not open a new stock front.".into());
        }
        trial.commit(&mut self.material);
        self.touch(dirty, orbit, self.r);
        if let Some(at) = tip {
            self.out
                .motions
                .push(motion(Kind::Lift, vec![at, orbit[0]]));
        }
        self.out.motions.push(entry);
        Ok(())
    }

    // With the right edge on stock, crossing the centre line would put
    // fresh material on the other side of the cutter.
    fn width_limit(&self) -> f64 {
        self.w / self.c
    }

    fn flow(
        &mut self,
        control: &Control<'_>,
        entry_error: f64,
        opening: Option<P>,
    ) -> Result<(), String> {
        let level = ((self.r + self.standoff) / self.cg + 0.5) as f32 + 0.013_7;
        let free = ((self.r + self.standoff) / self.cg - 0.5) as f32;
        let reach = self.distance_to_domain();

        let mut dm = Field {
            width: self.cw,
            height: self.ch,
            values: vec![0.; self.cw * self.ch],
        };
        let mut front = guide::Front::new(self.cw, self.ch, level);
        let mut trial = Trial::new(&self.material);
        let mut dirty = Some([0, self.cw - 1, 0, self.ch - 1]);
        let mut second = None;
        for _ in 0..MAX_PASSES {
            control.check()?;
            if !self.refresh(&mut dm, &mut front, &mut dirty, level + 3., |i, j| {
                self.guides_stock(&reach, i, j)
            }) {
                return Ok(());
            }
            let tip = self.tip();
            let Some(FrontChoice {
                guide: g,
                start,
                carry,
            }) = self.next_front(&dm, &front, tip, opening)
            else {
                if tip.is_none() && opening.is_some() {
                    return Err("No cutting front is open at the first level.".into());
                }
                let Some(opening) = self.entry_orbit(&dm, free) else {
                    return Ok(());
                };
                second = opening.second;
                self.open_front(opening.orbit, entry_error, tip, &mut trial, &mut dirty)?;
                continue;
            };
            // Take a second entry only as the closed spiral gives way to
            // one-way strokes, and only into solid material on this level.
            if !g.closed
                && let Some(centre) = second.take()
                && self.out.motions.last().is_some_and(|m| m.kind == Kind::Cut)
                && self
                    .material
                    .solid_square(self.fine(centre), 2. * self.r / self.c)
            {
                self.open_front(
                    round_orbit(centre, MAX_ORBIT * self.r),
                    entry_error,
                    tip,
                    &mut trial,
                    &mut dirty,
                )?;
                continue;
            }
            let stations = self.stations(&g, start, (self.r / STATIONS_PER_RADIUS).max(self.cg));

            let mut run = self.advance(&mut trial, &stations, carry, control)?;
            if run.cells == 0 && carry.is_some() {
                run = self.advance(&mut trial, &stations, None, control)?;
            }
            if run.cells == 0 {
                self.out.rejected_passes += 1;
                self.retire(&g, start, run.complete);
                continue;
            }
            // Returning through another part of the first cut can change
            // contact. Replay the selected transition and successor once on
            // the incoming material before advancing the stock front.
            trial.discard(&self.material);
            if !g.closed {
                self.roll_exit(&mut run, &mut trial)
            }
            // Advance can skip empty early stations. Prove travel to the
            // actual start again before crediting any removal.
            if tip.is_none()
                && let Some(site) = opening
                && !self.approach_clear(site, run.points[0])
            {
                return Err("The approach to the first cut crosses material.".into());
            }
            let motions = self.connect(&run, control, &dm, free, &mut trial)?;
            for mut motion in motions {
                if motion.kind == Kind::Cut {
                    let fresh_start = self.out.motions.last().map_or(opening.is_none(), |last| {
                        matches!(last.kind, Kind::Link | Kind::Lift)
                    });
                    if fresh_start {
                        self.lead_ins(&trial.stock, &mut motion);
                    }
                    self.touch(&mut dirty, &motion.points, self.r);
                    for (i, ab) in motion.points.windows(2).enumerate() {
                        if i % 128 == 0 {
                            control.check()?
                        }
                        let contact =
                            trial.sweep(self.fine(ab[0]), self.fine(ab[1]), self.r / self.c);
                        if contact.cells > 0 {
                            let limit = self.width_limit();
                            if contact.width > limit {
                                return Err("Continuous roughing could not keep the requested engagement at a join.".into());
                            }
                            self.out.load.push((contact.width / limit) as f32);
                        }
                    }
                }
                self.emit_continuous(motion);
            }
            trial.commit(&mut self.material);
            self.out.passes += 1;
        }
        Err("Continuous roughing exhausted its level work limit.".into())
    }

    // A failed start should not disqualify all other starts along a
    // contour. Retire its full length only after walking every station.
    fn retire(&mut self, guide: &Guide, start: usize, all: bool) {
        for &[x, y] in if all {
            &guide.points[..]
        } else {
            &guide.points[start..=(start + 1).min(guide.points.len() - 1)]
        } {
            let (i, j) = (x.floor() as usize, y.floor() as usize);
            for b in j.saturating_sub(1)..=(j + 1).min(self.ch - 1) {
                for a in i.saturating_sub(1)..=(i + 1).min(self.cw - 1) {
                    self.blocked[b * self.cw + a] = true;
                }
            }
        }
    }
}

#[test]
fn prepared_start_selects_the_open_front_and_cannot_ramp_into_solid() {
    let square = |x: f64, r: f64| vec![[x - r, -r], [x + r, -r], [x + r, r], [x - r, r]];
    let mut input = Input {
        radius: 1.,
        width_of_cut: 0.4,
        cell: Some(0.025),
        domain: vec![square(-6., 4.), square(6., 4.)],
        material: vec![
            square(-6., 5.),
            square(6., 5.),
            square(-6., 2.),
            square(6., 2.),
        ],
        link_clearance: None,
        min_clearing_width: None,
    };
    let plan =
        |input: &Input, x| plan_from_opening(input, 0., Some([x, 0.]), &|| false, &|_, _| 0.);
    for x in [-6., 6.] {
        let out = plan(&input, x).unwrap();
        let lead = &out.motions[0];
        assert_eq!(lead.kind, Kind::Cut);
        assert!(dist(lead.points[0], [x, 0.]) < 1.5);
        assert!(
            out.motions
                .iter()
                .any(|m| m.kind == Kind::Cut && m.points[0][0] * x < 0.)
        );
        assert!(out.load.iter().all(|load| *load <= 1.));
    }
    input.material.pop();
    assert!(plan(&input, 6.).is_err());
    assert!(plan(&input, f64::NAN).is_err());
}

#[test]
fn an_entry_can_fit_its_chords_but_not_the_intervening_arc() {
    // At half a sample step the supporting chord of R20 reaches only
    // 19.981 mm. Move a wall through the arc, then through the chord.
    let opening = |wall: f64, error: f64| {
        let (s, c) = chipwise_trig::sin_cos(std::f64::consts::PI / 72.);
        let point = |x: f64, y: f64| [c * x - s * y, s * x + c * y];
        let input = Input {
            radius: 24.,
            width_of_cut: 6.,
            cell: Some(0.5),
            domain: vec![vec![
                point(-30., -30.),
                point(wall, -30.),
                point(wall, 30.),
                point(-30., 30.),
            ]],
            material: vec![vec![[-50., -50.], [50., -50.], [50., 50.], [-50., 50.]]],
            link_clearance: None,
            min_clearing_width: None,
        };
        let mut planner = prepare(&input, window(&input).unwrap(), 0.);
        let mut trial = Trial::new(&planner.material);
        planner.open_front(
            round_orbit([0., 0.], 20.),
            error,
            None,
            &mut trial,
            &mut None,
        )?;
        Ok::<_, String>((planner.out.motions.pop().unwrap(), planner.material.count()))
    };
    let (round, remaining) = opening(20.1, 0.).unwrap();
    assert!(round.circle.is_some());
    let (fallback, left) = opening(19.995, 0.).unwrap();
    assert!(fallback.circle.is_none());
    assert_eq!(fallback.points, round.points);
    assert_eq!(left, remaining);
    assert!(opening(20.1, 0.2).unwrap().0.circle.is_none());
    let (inset, more_left) = opening(21., 0.2).unwrap();
    assert!(inset.circle.is_some());
    assert!(more_left > remaining);
    assert!(opening(19.97, 0.).is_err());
}

#[test]
fn an_entry_reaching_only_the_reserved_fringe_can_still_open_with_chords() {
    // A thin sliver at the landing is outside the inset sweep of radius
    // 1.6 + 1.8, but the exact fallback reaches to X3.6.
    let input = Input {
        radius: 2.,
        width_of_cut: 0.5,
        cell: Some(0.025),
        domain: vec![vec![[-5., -5.], [5., -5.], [5., 5.], [-5., 5.]]],
        material: vec![vec![[3.5, -0.1], [3.55, -0.1], [3.55, 0.1], [3.5, 0.1]]],
        link_clearance: None,
        min_clearing_width: None,
    };
    let mut planner = prepare(&input, window(&input).unwrap(), 0.);
    assert!(planner.material.count() > 0);
    let mut trial = Trial::new(&planner.material);
    planner
        .open_front(round_orbit([0., 0.], 1.6), 0.2, None, &mut trial, &mut None)
        .unwrap();
    assert_eq!(planner.material.count(), 0);
    assert!(planner.out.motions[0].circle.is_none());
}

#[cfg(test)]
#[test]
fn lead_ins_respect_the_live_pass_and_the_centre_domain() {
    let input = Input {
        radius: 1.,
        width_of_cut: 0.3,
        domain: vec![vec![[0., 0.], [9., 0.], [9., 7.], [0., 7.]]],
        material: vec![vec![[6.5, 1.], [8., 1.], [8., 4.], [6.5, 4.]]],
        cell: Some(0.05),
        min_clearing_width: None,
        link_clearance: Some(0.2),
    };
    let planner = prepare(&input, window(&input).unwrap(), 0.);
    let candidates = |a: P| {
        let b = [a[0] + 0.5, a[1]];
        let mut cut = motion(Kind::Cut, vec![a, b]);
        planner.lead_ins(&planner.material, &mut cut);
        assert_eq!(cut.points, [a, b]);
        cut.lead_ins
    };
    let open = candidates([5., 3.]);
    assert!(!open.is_empty());
    assert!(open.iter().all(|p| p[0] < 5.));
    assert!(candidates([6., 3.]).is_empty());
    assert!(candidates([0., 3.]).is_empty());
}
