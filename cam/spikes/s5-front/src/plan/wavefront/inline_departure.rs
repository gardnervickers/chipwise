//! Commit a stock-removing floor connection before the next pass.

use crate::{
    clearance::ClearedColumns,
    eval::{SectionTravelStock, TravelDomain, posted_block_seconds},
    section::{MoveKind, PassFamily, PathPoint, Point},
};

use super::super::{
    EPS, Join, LINK_MARGIN, Planner, Trial,
    geometry::{distance, lerp, scale, sub, unit},
    link::stock_route::{Router, Search},
    motion::{CutReplay, at, lifted_path},
};
use super::{chart::Chart, departure};

#[derive(Clone, serde::Serialize)]
pub(in crate::plan) struct Receipt {
    pub(in crate::plan) source_chord: usize,
    pub(in crate::plan) landing_chord: usize,
    from: Point,
    to: Point,
    pub(in crate::plan) retrace: Vec<[Point; 2]>,
    roll_off: Vec<[Point; 2]>,
    approach: Vec<[Point; 2]>,
    roll_off_mm: f64,
    approach_mm: f64,
    roll_off_area_mm2: f64,
    approach_area_mm2: f64,
}

struct State<'a> {
    stock: &'a ClearedColumns,
    section: &'a CutReplay,
    travel: &'a SectionTravelStock,
    domain: &'a TravelDomain,
    radius: f64,
    depth: f64,
}

struct Draft {
    stock: ClearedColumns,
    section: CutReplay,
    travel: SectionTravelStock,
    path: Vec<PathPoint>,
    engaged: bool,
}

impl State<'_> {
    fn clear(&self, a: Point, b: Point) -> bool {
        self.domain.legal(a, b)
            && self.stock.clear_link(a, b, self.depth)
            && self.travel.clear(a, b)
    }

    fn route(&self, a: Point, b: Point) -> Option<Vec<PathPoint>> {
        if a == b {
            return Some(Vec::new());
        }
        let points = if self.clear(a, b) {
            vec![b]
        } else {
            let Search::Found(points) =
                Router::default().search(self.stock, self.domain, a, b, self.depth, self.radius)
            else {
                return None;
            };
            points
        };
        let mut previous = a;
        points
            .into_iter()
            .map(|p| {
                if !self.clear(previous, p) {
                    return None;
                }
                previous = p;
                Some(at(p, self.depth, MoveKind::Link))
            })
            .collect()
    }

    fn cut(&self, draft: &mut Draft, a: PathPoint, b: Point) -> Option<PathPoint> {
        if !self.domain.legal(a.xy(), b) {
            return None;
        }
        draft.section.sweep(a.xy(), b, true, false).ok()?;
        draft.engaged |= self
            .section
            .committed_climb(&draft.stock, a.xy(), b, self.depth, false)
            .ok()?;
        let point = at(b, self.depth, MoveKind::Cut);
        draft.stock.stamp(a, point);
        draft.travel.stamp(a, point);
        draft.path.push(point);
        Some(point)
    }

    fn draft(&self) -> Draft {
        Draft {
            stock: self.stock.clone(),
            section: self.section.clone(),
            travel: self.travel.clone(),
            path: Vec::new(),
            engaged: false,
        }
    }

    fn roll(
        &self,
        draft: &mut Draft,
        from: PathPoint,
        heading: Point,
        radius: f64,
    ) -> Option<PathPoint> {
        let mut previous = from;
        for p in departure::arc(from.xy(), heading, radius, 1.0) {
            previous = self.cut(draft, previous, p)?;
            if draft.stock.clear_link(p, p, self.depth) && draft.travel.clear(p, p) {
                return Some(previous);
            }
        }
        None
    }

    fn approach(
        &self,
        from: Point,
        to: Point,
        heading: Point,
    ) -> Option<(Vec<PathPoint>, Vec<Point>)> {
        if self.clear(to, to) {
            return Some((self.route(from, to)?, Vec::new()));
        }
        for radius in [self.radius / 2.0, self.radius] {
            let mut reverse = vec![to];
            for p in departure::arc(to, scale(heading, -1.0), radius, -1.0) {
                if !self.domain.legal(*reverse.last()?, p) {
                    break;
                }
                if self.clear(p, p)
                    && let Some(route) = self.route(from, p)
                {
                    reverse.reverse();
                    return Some((route, reverse));
                }
                reverse.push(p);
            }
        }
        None
    }
}

struct Connection {
    path: Vec<PathPoint>,
    roll_off_mm: f64,
    approach_mm: f64,
    roll_off_area_mm2: f64,
    approach_area_mm2: f64,
    retrace_chords: usize,
    roll_off_chords: usize,
    approach_start: usize,
}

fn connect(
    snapshot: &State<'_>,
    from: PathPoint,
    incoming: Point,
    to: PathPoint,
    outgoing: Point,
    trial: &Trial,
    chart: Chart,
    air: &[(usize, usize, bool)],
    own: &[PathPoint],
) -> Option<Connection> {
    if snapshot.clear(from.xy(), to.xy())
        || (snapshot.clear(from.xy(), from.xy()) && snapshot.clear(to.xy(), to.xy()))
        || (snapshot.travel.clear(from.xy(), to.xy())
            && snapshot.domain.legal(from.xy(), to.xy())
            && (snapshot
                .stock
                .retraces_cut(from.xy(), to.xy(), snapshot.depth)
                || snapshot
                    .stock
                    .exterior_leg(from.xy(), to.xy(), snapshot.depth)
                || snapshot
                    .stock
                    .clear_fed_strip(from.xy(), to.xy(), snapshot.depth)))
    {
        return None;
    }
    let time = |path: &[PathPoint]| {
        std::iter::once(from)
            .chain(path.iter().copied())
            .zip(path.iter().copied())
            .map(|(a, b)| posted_block_seconds(a, b, snapshot.stock.model))
            .sum::<f64>()
    };
    let lift = || {
        let height = (snapshot.stock.clear_height(from.xy(), to.xy(), LINK_MARGIN) + LINK_MARGIN)
            .max(to.z_chart_depth + 1.0);
        time(&lifted_path(from, to, snapshot.stock, height, [to.xy()]))
    };
    let original_area = snapshot.travel.remaining_area_mm2();
    let mut source = from;
    let mut heading = incoming;
    let mut retrace = Vec::new();
    let mut retrace_length = 0.0;
    let mut back = own.windows(2).rev();
    loop {
        let radii = if snapshot.clear(source.xy(), source.xy()) {
            &[0.0][..]
        } else {
            &[snapshot.radius / 2.0, snapshot.radius][..]
        };
        for &radius in radii {
            let mut draft = snapshot.draft();
            draft.path.extend_from_slice(&retrace);
            let released = if radius == 0.0 {
                source
            } else if let Some(pose) = snapshot.roll(&mut draft, source, heading, radius) {
                pose
            } else {
                continue;
            };
            let roll_off_chords = draft.path.len();
            let roll_off_mm = length(source, &draft.path[retrace.len()..]);
            let after_roll_area = draft.travel.remaining_area_mm2();
            let rolled = State {
                stock: &draft.stock,
                section: &draft.section,
                travel: &draft.travel,
                ..*snapshot
            };
            let Some((route, approach)) = rolled.approach(released.xy(), to.xy(), outgoing) else {
                continue;
            };
            let landing = route.last().copied().unwrap_or(released);
            draft.path.extend(route);
            let mut previous = landing;
            let approach_start = draft.path.len();
            for p in approach {
                let Some(point) = snapshot.cut(&mut draft, previous, p) else {
                    break;
                };
                previous = point;
            }
            if previous.xy() != to.xy() || !draft.engaged || time(&draft.path) >= lift() {
                continue;
            }
            let approach_mm = length(landing, &draft.path[approach_start..]);
            let after_approach_area = draft.travel.remaining_area_mm2();
            if !body_clear(trial, chart, air, &mut draft.section) {
                continue;
            }
            return Some(Connection {
                path: draft.path,
                roll_off_mm,
                approach_mm,
                roll_off_area_mm2: original_area - after_roll_area,
                approach_area_mm2: after_roll_area - after_approach_area,
                retrace_chords: retrace.len(),
                roll_off_chords,
                approach_start,
            });
        }
        let Some(pair) = back.next() else {
            break;
        };
        let [a, b] = [pair[0], pair[1]];
        let length = distance(a.xy(), b.xy());
        if b.xy() != source.xy()
            || !b.kind.is_cut_pass()
            || a.z_chart_depth != snapshot.depth
            || b.z_chart_depth != snapshot.depth
            || length <= EPS
            || retrace_length + length > snapshot.radius
            || !snapshot.domain.legal(a.xy(), b.xy())
            || !snapshot.stock.retraces_cut(b.xy(), a.xy(), snapshot.depth)
            || !snapshot
                .stock
                .station_on_full_sweep(a, b, a.xy(), snapshot.depth)
            || !snapshot
                .stock
                .station_on_full_sweep(a, b, b.xy(), snapshot.depth)
            || !snapshot
                .travel
                .fed_travel_clear_at_true_radius(b.xy(), a.xy())
        {
            break;
        }
        retrace_length += length;
        source = at(a.xy(), snapshot.depth, MoveKind::Link);
        heading = unit(sub(a.xy(), b.xy()));
        retrace.push(source);
    }
    None
}

fn body_clear(
    trial: &Trial,
    chart: Chart,
    air: &[(usize, usize, bool)],
    section: &mut CutReplay,
) -> bool {
    trial.chain.windows(2).enumerate().all(|(i, pair)| {
        if trial.clear_chords.get(i) == Some(&true)
            || air
                .iter()
                .any(|&(first, last, _)| (first..last).contains(&i))
        {
            return true;
        }
        let finishing = trial
            .finish
            .iter()
            .any(|span| span.from == pair[0] && span.to == pair[1]);
        section
            .sweep(chart.world(pair[0]), chart.world(pair[1]), true, finishing)
            .is_ok()
    })
}

pub(in crate::plan) fn commit(planner: &mut Planner<'_>, trial: &mut Trial) {
    if !crate::spike_flag("S5_INLINE_DEPARTURES").is_some_and(|value| value == "1") {
        return;
    }
    if matches!(trial.join, Join::Continue) || trial.spiral || !trial.lead.is_empty() {
        return;
    }
    let Some(&end) = planner.path.last() else {
        return;
    };
    let before_retract = planner.path.len()
        - usize::from(
            end.kind == MoveKind::Retract
                && planner
                    .path
                    .iter()
                    .rev()
                    .nth(1)
                    .is_some_and(|p| p.xy() == end.xy()),
        );
    let [.., previous, from] = &planner.path[..before_retract] else {
        return;
    };
    if !from.kind.is_cut_pass()
        || previous.z_chart_depth != planner.level.depth
        || from.z_chart_depth != planner.level.depth
    {
        return;
    }
    let [to, following, ..] = trial.chain.as_slice() else {
        return;
    };
    let air = planner.contour_air(trial);
    let Some(replay) = planner.closed_arrivals.as_mut() else {
        return;
    };
    let Some((stock, section, travel, domain, radius, chart)) = replay.inline_state(&planner.path)
    else {
        return;
    };
    let from = chart.world_pose(*from);
    let previous = chart.world_pose(*previous);
    let to = at(chart.world(*to), from.z_chart_depth, MoveKind::Cut);
    let incoming = unit(sub(from.xy(), previous.xy()));
    let outgoing = unit(sub(chart.world(*following), to.xy()));
    if from.xy() == to.xy()
        || distance(from.xy(), previous.xy()) <= EPS
        || distance(chart.world(*following), to.xy()) <= EPS
    {
        return;
    }
    let state = State {
        stock,
        section,
        travel,
        domain,
        radius,
        depth: from.z_chart_depth,
    };
    // Check the same removal-free alternative as the motion stage before
    // replacing a provisional lift with any cutting.
    let end_index = before_retract - 1;
    let tail = planner
        .pass_tags
        .last()
        .filter(|tag| tag.last_chord == end_index)
        .map_or(end_index - 1, |tag| tag.first_chord.saturating_sub(1));
    let mut own: Vec<_> = planner.path[tail..before_retract]
        .iter()
        .map(|&pose| chart.world_pose(pose))
        .collect();
    let air_trial = [
        at(from.xy(), from.z_chart_depth + radius, MoveKind::Retract),
        at(to.xy(), from.z_chart_depth + radius, MoveKind::Rapid),
        at(to.xy(), from.z_chart_depth, MoveKind::Plunge),
        at(chart.world(*following), from.z_chart_depth, MoveKind::Cut),
    ];
    let mut plane = Some(travel.clone());
    let tagged = if planner
        .pass_tags
        .last()
        .is_some_and(|tag| tag.last_chord == end_index)
    {
        own.len() - 1
    } else {
        0
    };
    let mut cursor = own.len() - 1;
    if departure::connect(
        &air_trial,
        0,
        &mut own,
        stock,
        domain,
        &mut plane,
        &mut cursor,
        radius,
        || tagged,
    )
    .is_some()
    {
        return;
    }
    let own = if tagged > 0 { own.as_slice() } else { &[] };
    let Some(connection) = connect(
        &state, from, incoming, to, outgoing, trial, chart, &air, own,
    ) else {
        return;
    };

    let profile_chords = |start: PathPoint, points: &[PathPoint]| {
        std::iter::once(start)
            .chain(points.iter().copied())
            .zip(points.iter().copied())
            .map(|(a, b)| [a.xy(), b.xy()])
            .collect::<Vec<_>>()
    };
    let retrace = profile_chords(from, &connection.path[..connection.retrace_chords]);
    let roll_start = connection
        .retrace_chords
        .checked_sub(1)
        .map_or(from, |i| connection.path[i]);
    let roll_off = profile_chords(
        roll_start,
        &connection.path[connection.retrace_chords..connection.roll_off_chords],
    );
    let approach = if connection.approach_start == 0 {
        profile_chords(from, &connection.path)
    } else {
        profile_chords(
            connection.path[connection.approach_start - 1],
            &connection.path[connection.approach_start..],
        )
    };
    let mut material = planner.material.clone();
    let mut previous = planner.path[before_retract - 1].xy();
    let mut cut_mm = 0.0;
    let mut inline = Vec::with_capacity(connection.path.len());
    for (i, p) in connection.path.into_iter().enumerate() {
        // Do not snap a retrace to the planning lattice. It must return
        // to the stored vertex of the original cut after chart export.
        let b = if i < connection.retrace_chords {
            planner.path[before_retract - 2 - i].xy()
        } else {
            chart.local(p.xy())
        };
        if p.kind.is_cut_pass() {
            if !planner.legal(previous, b) {
                return;
            }
            let length = distance(previous, b);
            cut_mm += length;
            stamp(&mut material, previous, b);
        }
        inline.push(at(b, planner.level.depth, p.kind));
        previous = b;
    }
    // Keep the pass's exact chart start for the body and emitted chord tags.
    if let Some(last) = inline.last_mut() {
        [last.x, last.y] = trial.chain[0];
    }
    for (i, pair) in trial.chain.windows(2).enumerate() {
        if trial.clear_chords.get(i) != Some(&true)
            && !air
                .iter()
                .any(|&(first, last, _)| (first..last).contains(&i))
        {
            stamp(&mut material, pair[0], pair[1]);
        }
    }

    trial.material = material;
    trial.join = Join::Continue;
    trial.return_link.clear();
    planner.path.truncate(before_retract);
    super::arrival::rewind_trailing_travel(planner);
    let first = planner.path.len();
    previous = planner.path[first - 1].xy();
    for p in inline {
        if p.kind.is_cut_pass() {
            planner.field.stamp(previous, p.xy(), planner.radius);
            planner.cut_chords.insert(previous, p.xy(), planner.step);
        }
        planner.path.push(p);
        previous = p.xy();
    }
    planner.tag_passes_from(first, PassFamily::Unclassified);
    planner.cut_mm += cut_mm;
    planner.inline_transfers.push(Receipt {
        source_chord: first - 1,
        landing_chord: planner.path.len() - 1,
        from: from.xy(),
        to: to.xy(),
        retrace,
        roll_off,
        approach,
        roll_off_mm: connection.roll_off_mm,
        approach_mm: connection.approach_mm,
        roll_off_area_mm2: connection.roll_off_area_mm2,
        approach_area_mm2: connection.approach_area_mm2,
    });
}

fn stamp(material: &mut super::super::Material, a: Point, b: Point) {
    let n = (distance(a, b) / material.pitch).ceil().max(1.0) as usize;
    for i in 0..=n {
        material.stamp(lerp(a, b, i as f64 / n as f64));
    }
}

fn length(a: PathPoint, points: &[PathPoint]) -> f64 {
    std::iter::once(a)
        .chain(points.iter().copied())
        .zip(points.iter().copied())
        .map(|(a, b)| distance(a.xy(), b.xy()))
        .sum()
}
