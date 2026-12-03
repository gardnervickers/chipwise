//! Attribute the production leading-contact probes to spike path chords.

use std::collections::BTreeMap;

use chipwise_camcheck::{posted::PostedReplay, roughing::leading_contact};
use chipwise_geom::{Chart, Part, Point3, PointIn, Rigid, Unit3};
use chipwise_sim::{
    stock::{
        Settings,
        planning::{self, ProfileSlab, SlabRadius},
    },
    tool::{Component, Tool},
};
use chipwise_toolpath::MoveKind;
use serde::Serialize;

use crate::Bounds;

#[derive(Default, Serialize)]
pub(super) struct ChordContact {
    level: usize,
    chord: usize,
    kind: &'static str,
    pub(super) engaged_link_mm: f64,
    pub(super) wrong_direction_mm: f64,
    pub(super) engaged_link_moves: usize,
    pub(super) wrong_direction_moves: usize,
    first_chart_tip: Option<[f64; 3]>,
    first_chart_stock: Option<[f64; 3]>,
    first_contact_left_deg: u8,
    first_contact_right_deg: u8,
}

pub(super) fn check(
    replay: &PostedReplay,
    case: &chipwise_camcheck::Case,
    tool: &Tool,
    stock: Bounds,
    frame: Rigid<Chart, Part>,
    sources: &BTreeMap<(usize, usize), (usize, usize)>,
) -> Vec<ChordContact> {
    let radius = tool.diameter * 0.5;
    let profile = ProfileSlab {
        z: [0.0, tool.flute_length.min(tool.stickout)],
        radius: SlabRadius::Linear {
            low: radius,
            high: radius,
        },
        component: Component::Cutter,
    };
    let motion = &replay.sweep.motion;
    let cutting: Vec<_> = motion
        .moves
        .iter()
        .copied()
        .filter(|timed| !timed.rapid)
        .collect();
    let history = planning::sweep(
        &cutting,
        case.stock,
        &BTreeMap::from([(tool.number, vec![profile])]),
        Settings {
            spacing: Some(0.5),
            finish_tolerance: case.tolerance_mm,
        },
        None,
    )
    .unwrap()
    .stock
    .engagement_replay();
    let mut contacts = BTreeMap::<(usize, usize), ChordContact>::new();
    for (origin, timed) in motion.origins.iter().zip(&motion.moves) {
        let Some(&(level, chord)) = sources.get(&(origin.span, origin.item)) else {
            continue;
        };
        let from = origin.from.tip;
        let to = origin.to.tip;
        let is_link = origin.kind == MoveKind::Link;
        if !is_link
            && !(matches!(origin.kind, MoveKind::Cut | MoveKind::Lead)
                && (to.z - from.z).abs() < super::oracles::LEVEL_EPSILON)
        {
            continue;
        }
        let delta = (to - from).truncate();
        let length = delta.length();
        if length < 1e-7 {
            continue;
        }
        let heading = (delta / length).extend(0.0);
        let probes = (length / 0.20).ceil() as usize;
        let weight = length / probes as f64;
        let mut move_mm = 0.0;
        for i in 0..probes {
            let fraction = (i as f64 + 0.5) / probes as f64;
            let tip = from.lerp(to, fraction);
            let time = timed.t0 + (timed.t1 - timed.t0) * fraction;
            let mut first_stock = None;
            let mut left_stock = None;
            let left = Unit3::Z.get().cross(heading);
            let contact = leading_contact(heading, Unit3::Z.get(), |outward| {
                let point = tip + radius * outward + 1e-4 * Unit3::Z.get();
                let present = point.cmpge(Point3::from_array(stock.min)).all()
                    && point.cmple(Point3::from_array(stock.max)).all()
                    && !history.removed_before(point.to_array(), time);
                if present {
                    first_stock.get_or_insert(point);
                    if outward.dot(left) > 0.0 {
                        left_stock.get_or_insert(point);
                    }
                }
                present
            });
            let fails = if is_link {
                contact.total() > 0
            } else {
                contact.left > contact.right + 2
            };
            if fails {
                let chart = |p| {
                    frame
                        .inverse()
                        .apply_point(PointIn::new(p))
                        .into_inner()
                        .to_array()
                };
                contacts
                    .entry((level, chord))
                    .or_insert_with(|| ChordContact {
                        level,
                        chord,
                        kind: match origin.kind {
                            MoveKind::Link => "Link",
                            MoveKind::Lead => "Lead",
                            _ => "Cut",
                        },
                        first_chart_tip: Some(chart(tip)),
                        first_chart_stock: (if is_link { first_stock } else { left_stock })
                            .map(chart),
                        first_contact_left_deg: contact.left,
                        first_contact_right_deg: contact.right,
                        ..Default::default()
                    });
                move_mm += weight;
            }
        }
        if move_mm > 0.0 {
            let contact = contacts.get_mut(&(level, chord)).unwrap();
            if is_link {
                contact.engaged_link_mm += move_mm;
                contact.engaged_link_moves += usize::from(move_mm > 1e-7);
            } else {
                contact.wrong_direction_mm += move_mm;
                contact.wrong_direction_moves += 1;
            }
        }
    }
    contacts.into_values().collect()
}
