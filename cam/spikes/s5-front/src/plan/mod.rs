//! Level planner contract and chronological link certification.

mod arrival;
mod geometry;
mod helix;
mod link;
#[cfg(test)]
mod tests;

pub(crate) use helix::HelixEntry;
pub(crate) use link::{lifted_path, path_seconds};

use crate::{
    certification::TravelDomain,
    clearance::ClearedColumns,
    section::{LeadTag, Level, MoveKind, PassTag, Path, PathPoint, Point},
};

pub(super) const LINK_MARGIN: f64 = 0.05;
const EPS: f64 = 1e-8;

pub struct Planned {
    points: Path,
    pass_tags: Vec<PassTag>,
    lead_tags: Vec<LeadTag>,
    gaps: Option<Vec<LevelGap>>,
    entries: Vec<HelixEntry>,
    pocket_shortcuts: Vec<usize>,
    field_links: bool,
    /// Per pass, a floor route from the previous pass end to this pass
    /// start that the planner believes is clear. The certificate checks it.
    proposed_links: Vec<Option<Vec<Point>>>,
    /// The planner proposes its links and leaves the decision to the audit.
    judged: bool,
}

pub(crate) struct LevelGap {
    pub(crate) reason: chipwise_cam::engine::AdaptiveGapReason,
    pub(crate) area_mm2: f64,
    /// Rings in the level chart, with holes wound in the opposite direction.
    pub(crate) rings: Vec<Vec<[f64; 2]>>,
    pub(crate) depth: f64,
}

pub(super) struct Certified {
    pub(super) path: Path,
    // Inclusive end chords of the certified passes. A pocket pass can
    // contain several contact stretches joined by certified floor travel.
    pub(super) pass_ends: Vec<usize>,
    pub(super) skipped: Vec<LevelGap>,
    pub(super) exit_ready: bool,
}

impl Certified {
    pub(super) fn leave_for_later(mut self, level: &Level, stock: &ClearedColumns) -> Self {
        let mut paths: Vec<Vec<_>> = Vec::new();
        for edge in self.path.windows(2) {
            if edge[1].kind.is_cut_pass()
                || edge[1].kind == MoveKind::Lead
                || edge[1].kind.is_entry()
            {
                let [a, b] = [edge[0].xy(), edge[1].xy()];
                if a != b {
                    if let Some(run) = paths.last_mut().filter(|run| run.last() == Some(&a)) {
                        run.push(b);
                    } else {
                        paths.push(vec![a, b]);
                    }
                }
            }
        }
        self.skipped
            .extend(crate::polygon_flow::missed_arrival_gaps(
                level, stock, &paths,
            ));
        self.path.clear();
        self.pass_ends.clear();
        self
    }
}

impl Planned {
    /// Submit ordered flat cutting passes, with a Link proposal to each pass
    /// start and inclusive tags indexed by destination point. Point zero is
    /// the arrival anchor. The certificate replaces proposed travel and
    /// preserves every removing chord. Lead tags may overlap a pass.
    pub fn from_path(points: Path, pass_tags: Vec<PassTag>, lead_tags: Vec<LeadTag>) -> Self {
        Self {
            points,
            pass_tags,
            lead_tags,
            gaps: None,
            entries: Vec::new(),
            pocket_shortcuts: Vec::new(),
            field_links: false,
            proposed_links: Vec::new(),
            judged: false,
        }
    }

    pub(crate) fn with_proposed_links(mut self, links: Vec<Option<Vec<Point>>>) -> Self {
        self.proposed_links = links;
        self.judged = true;
        self
    }

    pub(crate) fn with_entries(mut self, entries: Vec<HelixEntry>) -> Self {
        self.entries = entries;
        self
    }

    pub(crate) fn with_gaps(mut self, gaps: Vec<LevelGap>) -> Self {
        self.gaps = (!gaps.is_empty()).then_some(gaps);
        self
    }

    pub(crate) fn with_pocket_shortcuts(mut self, passes: Vec<usize>) -> Self {
        self.pocket_shortcuts = passes;
        self
    }

    pub(crate) fn with_field_links(mut self, field_links: bool) -> Self {
        self.field_links = field_links;
        self
    }

    pub(super) fn take_gaps(&mut self) -> impl Iterator<Item = LevelGap> + use<> {
        self.gaps.take().into_iter().flatten()
    }

    /// The ordered passes as chart points, the entries that precede them
    /// and the floor route proposed to each pass start.
    #[allow(clippy::type_complexity)]
    pub(super) fn into_passes(
        self,
    ) -> Result<(Vec<Vec<Point>>, Vec<HelixEntry>, Vec<Option<Vec<Point>>>), String> {
        let mut passes = Vec::with_capacity(self.pass_tags.len());
        for tag in &self.pass_tags {
            let cut = (tag.first_chord > 0 && tag.first_chord <= tag.last_chord)
                .then(|| self.points.get(tag.first_chord - 1..=tag.last_chord))
                .flatten()
                .ok_or("Invalid level pass chord range")?;
            passes.push(cut.iter().map(|point| point.xy()).collect());
        }
        Ok((passes, self.entries, self.proposed_links))
    }

    pub(super) fn anchor(&self) -> Option<PathPoint> {
        self.points.first().copied()
    }

    pub(super) fn asks_judge(&self) -> bool {
        self.judged
    }

    pub(super) fn uses_field_links(&self) -> bool {
        self.field_links
    }

    pub(super) fn certify(
        self,
        level: &Level,
        stock: &mut ClearedColumns,
        rapid_floor: f64,
    ) -> Result<Certified, String> {
        self.certify_from(level, stock, rapid_floor, None)
    }

    pub(super) fn certify_from(
        self,
        level: &Level,
        stock: &mut ClearedColumns,
        rapid_floor: f64,
        incoming_pose: Option<PathPoint>,
    ) -> Result<Certified, String> {
        let started = std::time::Instant::now();
        let mut link_time = std::time::Duration::ZERO;
        level.validate(&self.points)?;
        if self.lead_tags.iter().any(|tag| {
            tag.first_chord == 0
                || tag.first_chord > tag.last_chord
                || tag.last_chord >= self.points.len()
        }) {
            return Err("Invalid level lead chord range".into());
        }
        let domain = TravelDomain::new(&level.section, level.tool_radius);
        let mut connections =
            link::Connections::new(level, &domain, rapid_floor)?.with_field_links(self.field_links);
        let anchor = self.anchor();
        let mut path: Path = incoming_pose.or(anchor).into_iter().collect();
        if anchor
            .is_some_and(|anchor| anchor.z_chart_depth < stock.model.blank_max[2] + LINK_MARGIN)
        {
            return Err("Level anchor is below blank clearance".into());
        }
        let mut pass_ends = Vec::new();
        let mut skipped = Vec::new();
        let mut cursor = 1;
        let mut entries = self.entries.into_iter().peekable();
        let mut previous_pocket = None;

        for index in 0..=self.pass_tags.len() {
            while let Some(entry) = entries.next_if(|entry| entry.before_pass == index) {
                previous_pocket = None;
                if entry.append(&mut path, level, stock, &domain, rapid_floor)? {
                    pass_ends.push(path.len() - 1);
                } else {
                    skipped.push(entry.orbit);
                }
            }
            let Some(tag) = self.pass_tags.get(index) else {
                break;
            };
            let first = tag.first_chord;
            let last = tag.last_chord;
            if first < cursor || first > last || last >= self.points.len() || first - cursor > 1 {
                return Err("Invalid level pass chord range".into());
            }
            let [start, next] = [self.points[first - 1], self.points[first]];
            if (first != cursor && start.kind != MoveKind::Link)
                || self.points[first - 1..=last]
                    .iter()
                    .any(|point| point.z_chart_depth != level.depth)
            {
                return Err("Level pass must start at its proposed floor station".into());
            }
            cursor = last + 1;
            let cut = &self.points[first - 1..=last];
            if cut.windows(2).any(|pair| {
                let [from, to] = [pair[0], pair[1]];
                !(to.kind.is_cut_pass() || to.kind == MoveKind::Lead) || from.xy() == to.xy()
            }) {
                return Err(format!("Invalid level {} removing chord", level.level));
            }
            // Two safe sample points can straddle a protected island corner.
            // Verify the actual chord before attempting its entry or stamping
            // anything into the causal stock used by subsequent passes.
            if cut
                .windows(2)
                .any(|pair| !domain.protected_clear(pair[0].xy(), pair[1].xy()))
            {
                skipped.push(cut.iter().map(|point| point.xy()).collect());
                continue;
            }
            // Later offsets may have been authored assuming the missed sweep.
            // Run their connectors and cutting checks against the actual stock
            // on a trial, so a rejected offset leaves no cuts or links behind.
            let recheck_load = !skipped.is_empty();
            let checkpoint = path.len();
            let mut trial = recheck_load.then(|| stock.clone());
            let active = trial.as_mut().unwrap_or(&mut *stock);
            let pocket_shortcut = self.pocket_shortcuts.binary_search(&index).is_ok();
            let link_started = std::time::Instant::now();
            let interlevel = incoming_pose.is_some() && pass_ends.is_empty();
            let connected = (interlevel
                && (connections.stay_down_to_level(&mut path, start, active)
                    || arrival::recover_ramp(&mut path, start, next, active, level, &connections)
                    || arrival::recover_helix(
                        &mut path,
                        start,
                        next,
                        active,
                        level,
                        &domain,
                        rapid_floor,
                    )
                    || arrival::recover_plunge(&mut path, start, active, &connections)))
                || connections.connect_pass_proposed(
                    &mut path,
                    start,
                    active,
                    pocket_shortcut,
                    self.proposed_links
                        .get(index)
                        .and_then(|link| link.as_deref()),
                )
                || arrival::recover_open_lead(
                    &mut path,
                    start,
                    next,
                    active,
                    level,
                    &mut connections,
                )
                || arrival::recover_staged_lead(
                    &mut path,
                    start,
                    next,
                    active,
                    level,
                    &mut connections,
                )
                || (!interlevel
                    && (arrival::recover_ramp(
                        &mut path,
                        start,
                        next,
                        active,
                        level,
                        &connections,
                    ) || arrival::recover_plunge(&mut path, start, active, &connections)));
            link_time += link_started.elapsed();
            if !connected {
                if std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
                    eprintln!(
                        "adapter-skip level={} pass={index} reason=no-connection start={:?}",
                        level.level,
                        start.xy()
                    );
                }
                skipped.push(cut.iter().map(|point| point.xy()).collect());
                continue;
            }
            let accepted = cut.windows(2).all(|pair| {
                let [from, to] = [pair[0], pair[1]];
                if recheck_load && !arrival::checks_climb(from, to, active, level, &domain) {
                    return false;
                }
                active.stamp(from, to);
                true
            });
            if !accepted {
                if std::env::var_os("CHIPWISE_CAM_OFFSET_DEBUG").is_some() {
                    eprintln!(
                        "adapter-skip level={} pass={index} reason=recheck start={:?}",
                        level.level,
                        start.xy()
                    );
                }
                path.truncate(checkpoint);
                connections.rewind();
                skipped.push(cut.iter().map(|point| point.xy()).collect());
                continue;
            }
            if let Some(trial) = trial {
                *stock = trial;
            }
            let joined = pocket_shortcut
                && previous_pocket.is_some_and(|previous| previous + 1 == index)
                && link::short_floor_link(
                    path[checkpoint - 1],
                    &path[checkpoint..],
                    level.depth,
                    level.tool_radius,
                );
            path.extend_from_slice(&cut[1..]);
            if joined {
                *pass_ends.last_mut().unwrap() = path.len() - 1;
            } else {
                pass_ends.push(path.len() - 1);
            }
            previous_pocket = pocket_shortcut.then_some(index);
        }
        if entries.next().is_some() {
            return Err("Level helix order does not match its planar passes".into());
        }
        if cursor != self.points.len() && !(self.points.is_empty() && pass_ends.is_empty()) {
            return Err("Level contains motion outside the submitted passes".into());
        }
        if pass_ends.is_empty() {
            path.clear();
        }
        let exit_ready = !self.field_links || connections.find_retract_column(&mut path, stock);
        if exit_ready && let Some(end) = pass_ends.last_mut() {
            *end = path.len() - 1;
        }
        let gaps_started = std::time::Instant::now();
        let skipped = crate::polygon_flow::missed_arrival_gaps(level, stock, &skipped);
        if std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some() {
            eprintln!(
                "adaptive-link level={} ms={:.3} certify_ms={:.3} gap_ms={:.3}",
                level.level,
                link_time.as_secs_f64() * 1_000.0,
                started.elapsed().as_secs_f64() * 1_000.0,
                gaps_started.elapsed().as_secs_f64() * 1_000.0,
            );
        }
        Ok(Certified {
            path,
            pass_ends,
            skipped,
            exit_ready,
        })
    }
}
