//! Find an access path for a disconnected legal centre component.

use std::collections::HashSet;

use crate::section::{MoveKind, PathPoint, Point, segments};

use super::super::{Block, EPS, Notice, Planner, geometry::{add, distance, lerp, sub}};
use super::{arrival, closed, entry_seed, frame::Frame, passes, poisson::Component};

#[derive(Default)]
pub(super) struct Search {
    attempted: HashSet<usize>,
}

impl Search {
pub(super) fn activate(
    &mut self,
    planner: &mut Planner<'_>,
    component: &Component,
    frame: Frame,
) -> Result<Option<Vec<Point>>, Block> {
    if planner.level.section.centre_domain_polylines.len() < 2 || !closed::owns(planner, component) {
        return Ok(None);
    }
    let Some(region) = component.points.iter().find_map(|&p| planner.pocket_domain(p)) else {
        return Ok(None);
    };
    if !self.attempted.insert(region) {
        return Ok(None);
    }
    let floor = |p: PathPoint| (p.z_chart_depth - planner.level.depth).abs() <= EPS;
    if planner.path.iter().copied().any(|p| {
        floor(p)
            && (p.kind.is_entry() || p.kind.is_cut_pass() || p.kind == MoveKind::Link)
            && planner.pocket_domain(p.xy()) == Some(region)
    }) {
        return Ok(None);
    }
    let mut stations = component.points.clone();
    stations.sort_by(|&a, &b| {
        distance(a, component.seed).total_cmp(&distance(b, component.seed))
            .then_with(|| frame.point_key(&[a]).cmp(&frame.point_key(&[b])))
    });
    if let Some(from) = planner.path.last().copied().filter(|&p| floor(p)) {
        let radius = passes::travel_radius(planner);
        let ring = &planner.level.section.centre_domain_polylines[region];
        let rim = segments(std::slice::from_ref(ring)).flat_map(|(a, b)| {
            let count = (distance(a, b) / planner.spacing).ceil().max(1.0) as usize;
            (0..count).map(move |i| lerp(a, b, i as f64 / count as f64))
        });
        if let Some(to) = stations.iter().copied().chain(rim).find(|&p| {
            planner.legal(from.xy(), p)
                && planner.field.clear_link(from.xy(), p, radius)
                && planner.material.clear_capsule(from.xy(), p, radius)
        }) {
            planner.emit(to, planner.level.depth, MoveKind::Link);
            planner.fallbacks.push(Notice {
                kind: "closed_component_entry",
                location: to,
                reason: "fed from the adjacent cleared cutter swath",
            });
            return Ok(Some(vec![from.xy(), to]));
        }
    }

    let source = &planner.level.before_path;
    let templates: Vec<_> = source
        .chunk_by(|a, b| a.kind.is_entry() && b.kind.is_entry())
        .filter(|path| path.len() > 2 && path.iter().all(|p| p.kind == MoveKind::Ramp))
        .filter_map(|path| {
            let last = path.last()?;
            if !floor(*last) {
                return None;
            }
            let centre = entry_seed::orbit_centre(path, planner.material.pitch)?;
            let first = source.iter().position(|p| std::ptr::eq(p, &path[0]))?;
            let entry = source.get(first.checked_sub(1)?..first + path.len())?;
            (entry[0].z_chart_depth >= planner.level.top - EPS).then_some((centre, entry))
        })
        .collect();
    for at in stations.into_iter().take(super::closed::START_LIMIT) {
        for &(centre, entry) in &templates {
            let offset = sub(at, centre);
            let moved: Vec<_> = entry.iter().copied().map(|mut p| {
                [p.x, p.y] = add(p.xy(), offset);
                p
            }).collect();
            if !moved.windows(2).all(|chord| planner.legal(chord[0].xy(), chord[1].xy())) {
                continue;
            }
            let before = planner.reused_entry_chords;
            planner.replay_entry_only(&moved);
            if planner.reused_entry_chords == before {
                continue;
            }
            let first = planner.path.len() - (moved.len() - 1);
            arrival::record_entry(planner, first);
            let location = moved.last().map_or(at, |p| p.xy());
            planner.fallbacks.push(Notice {
                kind: "closed_component_entry",
                location,
                reason: "new helical descent using the verified source entry geometry",
            });
            entry_seed::grow(planner, &moved);
            return Ok(Some(planner.path[first - 1..].iter().map(|p| p.xy()).collect()));
        }
    }
    Err(Block {
        at: component.seed,
        reason: "enclosed entry has no cleared fed route or legal source helix placement",
    })
}
}
