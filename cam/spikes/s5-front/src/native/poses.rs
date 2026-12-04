use chipwise_cam::engine::OperationFrame;
use chipwise_camcore::pattern::{Pass, PassInfo};
use chipwise_geom::{Curve3, Point3, PointIn};
use chipwise_toolpath::{Feed, Move, MoveKind as Kind, MoveTag, PoseSample, Span, Toolpath};
use serde::Serialize;

use crate::{
    clearance::PostedModel,
    section::{Level, MoveKind, PathPoint},
};

#[derive(Serialize)]
pub(super) struct Block {
    pass: u32,
    first_chord: usize,
    last_chord: usize,
}

#[derive(Serialize)]
pub(super) struct Mapping {
    blocks: Vec<Block>,
    /// The resolver admits no rapid or retract in an explicit pose block.
    /// Record their exact chart geometry so a native re-link is observable.
    transfers: Vec<Transfer>,
    fed_links: usize,
}

#[cfg(feature = "prepared-native")]
impl Mapping {
    pub(super) fn pass_for(&self, chord: usize) -> Option<u32> {
        self.blocks
            .iter()
            .find(|block| chord <= block.last_chord)
            .or_else(|| self.blocks.last())
            .map(|block| block.pass)
    }
}

#[derive(Serialize)]
struct Transfer {
    source_chord: usize,
    from: PathPoint,
    to: PathPoint,
}

pub(super) fn append(
    path: &[PathPoint],
    level: &Level,
    frame: &OperationFrame,
    model: PostedModel,
    passes: &mut Vec<Pass>,
) -> Result<Mapping, String> {
    let mut mapping = Mapping {
        blocks: Vec::new(),
        transfers: Vec::new(),
        fed_links: 0,
    };
    let mut samples = Vec::new();
    let mut first = 0;
    let pose = |point: PathPoint, kind, feed| PoseSample {
        tip: frame
            .frame
            .apply_point(PointIn::new(Point3::new(
                point.x,
                point.y,
                point.z_chart_depth,
            )))
            .into_inner(),
        axis: frame.axis,
        kind,
        feed,
        contact: None,
        tag: MoveTag::default(),
    };
    let mut finish = |samples: &mut Vec<PoseSample>, first, last, mapping: &mut Mapping| {
        if samples.is_empty() {
            return Ok::<_, String>(());
        }
        let id = u32::try_from(passes.len()).map_err(|_| "Native pass ID overflow")?;
        let mut info = PassInfo::cut(id, level.depth);
        // The submitted pose sequence includes any material entry. The
        // native linker still needs to prove access to its first pose.
        info.prepared_entry = true;
        passes.push(Pass::Poses {
            info,
            samples: std::mem::take(samples),
        });
        mapping.blocks.push(Block {
            pass: id,
            first_chord: first,
            last_chord: last,
        });
        Ok(())
    };
    for (index, pair) in path.windows(2).enumerate() {
        let i = index + 1;
        let [from, to] = [pair[0], pair[1]];
        if from.xy() == to.xy() && from.z_chart_depth == to.z_chart_depth {
            continue;
        }
        // A fed axial withdrawal or clearance descent belongs at a native
        // transfer boundary. Keep the original spike leg in the provenance.
        let on_floor = from.z_chart_depth == level.depth && to.z_chart_depth == level.depth;
        let motion = match to.kind {
            MoveKind::Cut | MoveKind::WallContour => Some((Kind::Cut, model.cut_feed_mm_min)),
            MoveKind::Lead => Some((Kind::Lead, model.cut_feed_mm_min)),
            MoveKind::Ramp => Some((Kind::Ramp, model.entry_feed_mm_min)),
            MoveKind::Plunge => Some((Kind::Plunge, model.entry_feed_mm_min)),
            MoveKind::Link | MoveKind::Rapid if on_floor && from.xy() != to.xy() => {
                Some((Kind::Link, model.cut_feed_mm_min))
            }
            MoveKind::Link | MoveKind::Rapid | MoveKind::Retract => None,
        };
        let Some((kind, value)) = motion else {
            finish(&mut samples, first, i - 1, &mut mapping)?;
            mapping.transfers.push(Transfer {
                source_chord: i,
                from,
                to,
            });
            continue;
        };
        let feed = Feed::PerMinute(value);
        if samples.is_empty() {
            first = i;
            // Sample zero labels no motion. The resolver requires a cutting
            // label there, even when the first real chord is a fed link.
            samples.push(pose(
                from,
                if kind == Kind::Link { Kind::Cut } else { kind },
                feed,
            ));
        }
        samples.push(pose(to, kind, feed));
        mapping.fed_links += usize::from(kind == Kind::Link);
    }
    finish(
        &mut samples,
        first,
        path.len().saturating_sub(1),
        &mut mapping,
    )?;
    Ok(mapping)
}

#[derive(Serialize)]
pub(super) struct Coverage {
    supplied: usize,
    fed_links: usize,
    pub missing: usize,
    first_missing: Option<Witness>,
}

#[derive(Serialize)]
struct Witness {
    pass: u32,
    chord: usize,
    from: Point3,
    to: Point3,
    kind: Kind,
}

fn covered_prefix(samples: &[PoseSample], candidate: &Move) -> Option<usize> {
    let first = samples.first()?;
    let Curve3::Line { from, to } = candidate.curve else {
        return None;
    };
    if first.tip != from || from == to {
        return None;
    }
    let delta = to - from;
    let axis = delta.abs().max_position();
    // Allow only arithmetic roundoff when checking for coalesced collinear
    // chords. Any trim, reversal or shortened endpoint needs a new proof.
    let roundoff = 32.0 * f64::EPSILON * from.abs().max(to.abs()).max_element().max(1.0);
    let mut previous = 0.0;
    for (i, sample) in samples.iter().enumerate().skip(1) {
        if sample.kind != candidate.kind
            || sample.feed != candidate.feed
            || sample.axis != first.axis
        {
            return None;
        }
        if sample.tip == to {
            return Some(i);
        }
        let offset = sample.tip - from;
        let t = offset[axis] / delta[axis];
        if t <= previous || t >= 1.0 || (offset - t * delta).abs().max_element() > roundoff {
            return None;
        }
        previous = t;
    }
    None
}

pub(super) fn coverage(passes: &[Pass], path: &Toolpath) -> Coverage {
    let mut actual = path
        .spans
        .iter()
        .filter_map(|span| match span {
            Span::ConstantAxis { axis, moves } => Some(moves.iter().map(move |m| (*axis, m))),
            _ => None,
        })
        .flatten()
        .peekable();
    let mut result = Coverage {
        supplied: 0,
        fed_links: 0,
        missing: 0,
        first_missing: None,
    };
    for pass in passes {
        let Pass::Poses { info, samples } = pass else {
            continue;
        };
        result.supplied += samples.len().saturating_sub(1);
        result.fed_links += samples
            .iter()
            .skip(1)
            .filter(|s| s.kind == Kind::Link)
            .count();
        let mut i = 0;
        while i + 1 < samples.len() {
            let pair = &samples[i..=i + 1];
            let (from, to, kind) = (pair[0].tip, pair[1].tip, pair[1].kind);
            while actual
                .peek()
                .is_some_and(|(_, m)| m.tag.pass != Some(info.id))
            {
                if actual
                    .peek()
                    .and_then(|(_, m)| m.tag.pass)
                    .is_some_and(|id| id > info.id)
                {
                    break;
                }
                actual.next();
            }
            let mut covered = None;
            let mut trial = actual.clone();
            while trial
                .peek()
                .is_some_and(|(_, m)| m.tag.pass == Some(info.id))
            {
                let Some((axis, candidate)) = trial.next() else {
                    break;
                };
                if axis == pair[0].axis
                    && let Some(count) = covered_prefix(&samples[i..], candidate)
                {
                    covered = Some(count);
                    break;
                }
            }
            if let Some(count) = covered {
                actual = trial;
                i += count;
            } else {
                result.missing += 1;
                result.first_missing.get_or_insert(Witness {
                    pass: info.id,
                    chord: i + 1,
                    from,
                    to,
                    kind,
                });
                i += 1;
            }
        }
    }
    result
}

