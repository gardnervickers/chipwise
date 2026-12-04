//! Level planner contract and chronological link certification.

mod arrival;
mod geometry;
mod helix;
mod link;

pub(crate) use helix::HelixEntry;
pub(super) use link::{lifted_path, path_seconds};

use crate::{
    certification::TravelDomain,
    clearance::ClearedColumns,
    section::{LeadTag, Level, MoveKind, PassTag, Path, PathPoint},
};

pub(super) const LINK_MARGIN: f64 = 0.05;
const EPS: f64 = 1e-8;

pub struct Planned {
    points: Path,
    pass_tags: Vec<PassTag>,
    lead_tags: Vec<LeadTag>,
    gaps: Option<Vec<LevelGap>>,
    entries: Vec<HelixEntry>,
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
    // One inclusive end chord per source pass. Its ID also covers the
    // certified travel and recovery leads on the way to that pass.
    pub(super) pass_ends: Vec<usize>,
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
        }
    }

    pub(crate) fn with_entries(mut self, entries: Vec<HelixEntry>) -> Self {
        self.entries = entries;
        self
    }

    pub(crate) fn with_gaps(mut self, gaps: Vec<LevelGap>) -> Self {
        self.gaps = (!gaps.is_empty()).then_some(gaps);
        self
    }

    pub(super) fn take_gaps(&mut self) -> impl Iterator<Item = LevelGap> + use<> {
        self.gaps.take().into_iter().flatten()
    }

    pub(super) fn anchor(&self) -> Option<PathPoint> {
        self.points.first().copied()
    }

    pub(super) fn certify(
        self,
        level: &Level,
        stock: &mut ClearedColumns,
        rapid_floor: f64,
    ) -> Result<Certified, String> {
        level.validate(&self.points)?;
        if self.lead_tags.iter().any(|tag| {
            tag.first_chord == 0
                || tag.first_chord > tag.last_chord
                || tag.last_chord >= self.points.len()
        }) {
            return Err("Invalid level lead chord range".into());
        }
        let domain = TravelDomain::new(&level.section, level.tool_radius);
        let mut connections = link::Connections::new(level, &domain, rapid_floor)?;
        let mut path: Path = self.anchor().into_iter().collect();
        if path
            .first()
            .is_some_and(|anchor| anchor.z_chart_depth < stock.model.blank_max[2] + LINK_MARGIN)
        {
            return Err("Level anchor is below blank clearance".into());
        }
        let mut pass_ends = Vec::new();
        let mut cursor = 1;
        let mut entries = self.entries.into_iter().peekable();

        for index in 0..=self.pass_tags.len() {
            while let Some(entry) = entries.next_if(|entry| entry.before_pass == index) {
                entry.append(&mut path, level, stock, &domain, rapid_floor)?;
                pass_ends.push(path.len() - 1);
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
            if !connections.connect(&mut path, start, stock)
                && !arrival::recover_open_lead(
                    &mut path,
                    start,
                    next,
                    stock,
                    level,
                    &mut connections,
                )
                && !arrival::recover_staged_lead(
                    &mut path,
                    start,
                    next,
                    stock,
                    level,
                    &mut connections,
                )
            {
                return Err(format!(
                    "Level {} pass {} has no certified arrival at {:?}",
                    level.level,
                    index,
                    start.xy(),
                ));
            }
            for pair in self.points[first - 1..=last].windows(2) {
                let [from, to] = [pair[0], pair[1]];
                if !(to.kind.is_cut_pass() || to.kind == MoveKind::Lead) || from.xy() == to.xy() {
                    return Err(format!("Invalid level {} removing chord", level.level));
                }
                stock.stamp(from, to);
                path.push(to);
            }
            pass_ends.push(path.len() - 1);
            cursor = last + 1;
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
        Ok(Certified { path, pass_ends })
    }
}
