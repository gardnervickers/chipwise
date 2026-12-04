use chipwise_cam::engine::OperationFrame;
use chipwise_camcore::pattern::{Pass, PassInfo};
use chipwise_geom::{Curve3, Point3, PointIn};
use chipwise_toolpath::{Feed, MoveKind as Kind, MoveTag, PoseSample, Span, Toolpath};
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
        let motion = match to.kind {
            MoveKind::Cut | MoveKind::WallContour => Some((Kind::Cut, model.cut_feed_mm_min)),
            MoveKind::Lead => Some((Kind::Lead, model.cut_feed_mm_min)),
            MoveKind::Ramp => Some((Kind::Ramp, model.entry_feed_mm_min)),
            MoveKind::Plunge => Some((Kind::Plunge, model.entry_feed_mm_min)),
            MoveKind::Link if from.xy() != to.xy() => Some((Kind::Link, model.cut_feed_mm_min)),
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

pub(super) fn coverage(passes: &[Pass], path: &Toolpath) -> Coverage {
    let mut actual = path
        .spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.iter().collect::<Vec<_>>(),
            _ => Vec::new(),
        })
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
        for (i, pair) in samples.windows(2).enumerate() {
            result.supplied += 1;
            let (from, to, kind) = (pair[0].tip, pair[1].tip, pair[1].kind);
            result.fed_links += usize::from(kind == Kind::Link);
            while actual.peek().is_some_and(|m| m.tag.pass != Some(info.id)) {
                if actual
                    .peek()
                    .and_then(|m| m.tag.pass)
                    .is_some_and(|id| id > info.id)
                {
                    break;
                }
                actual.next();
            }
            let mut found = false;
            while actual.peek().is_some_and(|m| m.tag.pass == Some(info.id)) {
                let Some(candidate) = actual.next() else {
                    break;
                };
                if candidate.kind == kind && candidate.curve == (Curve3::Line { from, to }) {
                    found = true;
                    break;
                }
            }
            if !found {
                result.missing += 1;
                result.first_missing.get_or_insert(Witness {
                    pass: info.id,
                    chord: i + 1,
                    from,
                    to,
                    kind,
                });
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::{Orientation, Section};
    use chipwise_geom::Unit3;

    #[test]
    fn prepared_cut_and_fed_chord_keep_their_endpoints() {
        let point = |x, kind| PathPoint {
            x,
            y: 0.0,
            z_chart_depth: -1.0,
            kind,
        };
        let path = [
            point(0.0, MoveKind::Cut),
            point(1.0, MoveKind::Cut),
            point(0.0, MoveKind::Link),
            PathPoint {
                z_chart_depth: 0.0,
                ..point(0.0, MoveKind::Link)
            },
            point(2.0, MoveKind::Rapid),
            point(3.0, MoveKind::Cut),
        ];
        let level = Level {
            level: 0,
            top: 0.0,
            depth: -1.0,
            tool_radius: 1.0,
            stepover: 0.25,
            max_engagement_rad: 0.5,
            section: Section {
                orientation: Orientation::CcwOuterCwHoles,
                stock_polylines: vec![],
                removable_polylines: vec![],
                centre_domain_polylines: vec![],
                wall_offset_polylines: vec![],
                protected_polylines: vec![],
                protected_geometry: None,
                wall_geometry: None,
                domain_geometry: None,
                local_refinement: false,
                approach_stock_polylines: None,
                edges: vec![],
            },
            before_path: vec![],
        };
        let frame = OperationFrame {
            frame: chipwise_geom::Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap(),
            axis: Unit3::Z,
        };
        let model = PostedModel {
            blank_min: [0.0; 3],
            blank_max: [1.0; 3],
            cut_feed_mm_min: 120.0,
            entry_feed_mm_min: 30.0,
            flute_length_mm: 2.0,
        };
        let mut passes = Vec::new();
        let mapping = append(&path, &level, &frame, model, &mut passes).unwrap();
        assert_eq!(mapping.fed_links, 1);
        assert_eq!(mapping.transfers.len(), 2);
        assert_eq!(passes.len(), 2);
        let Pass::Poses { info, samples } = &passes[0] else {
            panic!("expected explicit poses");
        };
        assert!(info.prepared_entry);
        assert_eq!(samples[1].tip, Point3::new(1.0, 0.0, -1.0));
        assert_eq!(samples[2].tip, samples[0].tip);
        assert_eq!(samples[2].kind, Kind::Link);
        assert_eq!(samples[2].feed, Feed::PerMinute(120.0));
    }
}
