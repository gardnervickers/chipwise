//! The lead block shared by every toolpath that enters and leaves along its
//! cut: a horizontal arc, a straight segment on its outer end and a vertical
//! arc, for the lead in and for the lead out.

use chipwise_camcore::link::{
    LeadBlock, LeadLog, LeadObstacle, LeadSelection, LeadShape, LeadStyle, LinkOptions,
    PieceLinkReport,
};
use chipwise_geom::Point3;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::PlanOperation;
use super::spec::params::{
    LEAD_IN_LINE, LEAD_IN_PERPENDICULAR, LEAD_IN_RADIUS, LEAD_IN_SWEEP, LEAD_IN_VERTICAL,
    LEAD_OUT_DIFFERENT, LEAD_OUT_LINE, LEAD_OUT_PERPENDICULAR, LEAD_OUT_RADIUS, LEAD_OUT_SWEEP,
    LEAD_OUT_VERTICAL, LEAD_OVERLAP, Param,
};
use crate::Operation;

/// The leads of one toolpath. `None` is no lead at that end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Leads {
    pub lead_in: Option<LeadShape>,
    pub lead_out: Option<LeadShape>,
    /// Distance in mm a closed finishing pass cuts past its start.
    pub overlap: f64,
}

struct End {
    name: &'static str,
    radius: &'static Param<f64>,
    sweep: &'static Param<f64>,
    line: &'static Param<f64>,
    perpendicular: &'static Param<bool>,
    vertical: &'static Param<f64>,
}

const LEAD_IN: End = End {
    name: "Lead-in",
    radius: &LEAD_IN_RADIUS,
    sweep: &LEAD_IN_SWEEP,
    line: &LEAD_IN_LINE,
    perpendicular: &LEAD_IN_PERPENDICULAR,
    vertical: &LEAD_IN_VERTICAL,
};
const LEAD_OUT: End = End {
    name: "Lead-out",
    radius: &LEAD_OUT_RADIUS,
    sweep: &LEAD_OUT_SWEEP,
    line: &LEAD_OUT_LINE,
    perpendicular: &LEAD_OUT_PERPENDICULAR,
    vertical: &LEAD_OUT_VERTICAL,
};

impl Leads {
    /// Native keys of the lead shapes.
    pub(crate) fn shape_keys() -> [&'static str; 11] {
        [
            LEAD_IN_RADIUS.key(),
            LEAD_IN_SWEEP.key(),
            LEAD_IN_LINE.key(),
            LEAD_IN_PERPENDICULAR.key(),
            LEAD_IN_VERTICAL.key(),
            LEAD_OUT_DIFFERENT.key(),
            LEAD_OUT_RADIUS.key(),
            LEAD_OUT_SWEEP.key(),
            LEAD_OUT_LINE.key(),
            LEAD_OUT_PERPENDICULAR.key(),
            LEAD_OUT_VERTICAL.key(),
        ]
    }

    /// Arc radius used when none is set: half the cutter radius, kept
    /// between 0.25 and 2 mm.
    pub(crate) fn default_radius(cutter_radius: f64) -> f64 {
        (cutter_radius * 0.5).clamp(0.25, 2.0)
    }

    /// Read the lead block of an operation. An arc radius that is not set is
    /// `default_radius`; the other sizes default to none and the sweep to a
    /// quarter circle. The lead out copies the lead in unless it is set apart.
    pub(crate) fn of(operation: PlanOperation<'_>, default_radius: f64) -> Result<Self, String> {
        Self::read(
            |key| {
                operation
                    .overrides()
                    .get(key)
                    .or_else(|| operation.params().get(key)?.get("value"))
                    .or_else(|| operation.calculated().get(key))
                    .filter(|value| !value.is_null())
            },
            default_radius,
        )
    }

    /// Read the lead block through `get`, which finds the value of a native key.
    pub(crate) fn read<'a>(
        get: impl Fn(&'static str) -> Option<&'a Value>,
        default_radius: f64,
    ) -> Result<Self, String> {
        let end = |end: &End| {
            let size = |param: &'static Param<f64>, what: &str, default: f64| match get(param.key())
            {
                None => Ok(default),
                Some(value) => param
                    .decode(Some(value))
                    .filter(|size| *size >= 0.0)
                    .ok_or_else(|| format!("{} {what} must be zero or more.", end.name)),
            };
            let radius = size(end.radius, "radius", default_radius)?;
            let sweep = match get(end.sweep.key()) {
                None => 90.0,
                Some(value) => end
                    .sweep
                    .decode(Some(value))
                    .filter(|sweep| *sweep > 0.0 && *sweep <= 180.0)
                    .ok_or_else(|| {
                        format!(
                            "{} sweep angle must be more than 0° and at most 180°.",
                            end.name
                        )
                    })?,
            };
            let perpendicular = match get(end.perpendicular.key()) {
                None => false,
                Some(value) => end
                    .perpendicular
                    .decode(Some(value))
                    .ok_or_else(|| format!("{} perpendicular line must be on or off.", end.name))?,
            };
            let shape = LeadShape {
                radius,
                sweep: sweep.to_radians(),
                line_length: size(end.line, "line length", 0.0)?,
                perpendicular,
                vertical_radius: size(end.vertical, "vertical radius", 0.0)?,
            };
            // A vertical arc needs an arc or a line to stand on.
            Ok::<_, String>((shape.radius > 0.0 || shape.line_length > 0.0).then_some(shape))
        };
        let lead_in = end(&LEAD_IN)?;
        let different = match get(LEAD_OUT_DIFFERENT.key()) {
            None => false,
            Some(value) => LEAD_OUT_DIFFERENT
                .decode(Some(value))
                .ok_or("Different lead out must be on or off.")?,
        };
        let overlap = match get(LEAD_OVERLAP.key()) {
            None => 0.0,
            Some(value) => LEAD_OVERLAP
                .decode(Some(value))
                .filter(|overlap| *overlap >= 0.0)
                .ok_or("Finishing overlap must be zero or more.")?,
        };
        Ok(Self {
            lead_in,
            lead_out: if different { end(&LEAD_OUT)? } else { lead_in },
            overlap,
        })
    }

    /// Offer these leads to the linker ahead of the styles `links` already
    /// holds for each end, and log which went in. A lead with no vertical
    /// arc is offered next on one of `rise(lead)`, where `rise` gives one,
    /// so it can start above stock standing beside the cut and come down to
    /// depth off it; that still counts as the lead as set. An end with no
    /// lead keeps its styles.
    pub(crate) fn offer(
        &self,
        links: &mut LinkOptions,
        rise: impl Fn(LeadShape) -> Option<f64>,
    ) -> LeadRecord {
        let mut as_set = [0; 2];
        for ((styles, lead), as_set) in [
            (&mut links.leads.inbound, self.lead_in),
            (&mut links.leads.outbound, self.lead_out),
        ]
        .into_iter()
        .zip(&mut as_set)
        {
            let Some(lead) = lead else { continue };
            let mut offered = vec![LeadStyle::Shape(lead)];
            if lead.vertical_radius == 0.0
                && let Some(rise) = rise(lead).filter(|rise| *rise > 0.0)
            {
                offered.push(LeadStyle::Shape(LeadShape {
                    vertical_radius: rise,
                    ..lead
                }));
            }
            *as_set = offered.len();
            styles.splice(0..0, offered);
        }
        let log = LeadLog::default();
        links.runtime.lead_log = Some(log.clone());
        LeadRecord { log, as_set }
    }
}

/// The linker's log of the leads [`Leads::offer`] gave it.
pub(crate) struct LeadRecord {
    log: LeadLog,
    /// How many of each end's first styles are the lead as set.
    as_set: [usize; 2],
}

impl LeadRecord {
    /// The leads of the last accepted plan that did not go in as set.
    pub(crate) fn outcomes(&self) -> Vec<LeadOutcome> {
        outcomes_except(&self.log.pieces(), self.as_set)
    }
}

/// Length in mm of the straight lead, square to the cut, that a profile
/// under wear compensation takes while none of its lead shape is set: its
/// control turns compensation on and off along it.
pub(crate) const WEAR_LEAD_LINE_MM: f64 = 2.0;

/// The lead-in a toolpath takes before its lead settings are changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DefaultLead {
    /// A quarter arc of this radius in mm.
    Arc(f64),
    /// A [`WEAR_LEAD_LINE_MM`] line square to the cut.
    WearLine,
}

/// Whether any part of the lead shape is set, read through `get`.
pub(crate) fn shape_set<'a>(get: impl Fn(&'static str) -> Option<&'a Value>) -> bool {
    Leads::shape_keys()
        .into_iter()
        .any(|key| get(key).is_some())
}

/// Default lead size for 2D Contour and the custom surface lead editor.
/// An unset radius stays cutter-sized once other lead settings change; a
/// profile under wear compensation takes its straight lead only while none
/// is set. `tool` is the toolpath's cutter from the tool library.
pub fn default_lead(operation: &Operation, tool: &Value) -> Option<DefaultLead> {
    use super::spec::{
        OpKind,
        params::{COMPENSATION, FINISH_LEADS, finish_lead_default},
        targets,
    };
    let get = |key: &'static str| {
        operation
            .overrides
            .get(key)
            .filter(|value| !value.is_null())
    };
    match operation.kind {
        targets::OUTSIDE_PROFILE => {
            if COMPENSATION.decode(get(COMPENSATION.key())) == Some("wear") && !shape_set(get) {
                return Some(DefaultLead::WearLine);
            }
        }
        OpKind::WaterlineFinish
        | OpKind::ParallelFinish
        | OpKind::GuidedFinish
        | OpKind::ScallopFinish
        | OpKind::SteepShallowFinish => {
            let mode = FINISH_LEADS
                .decode(get(FINISH_LEADS.key()))
                .unwrap_or_else(|| finish_lead_default(operation.kind, shape_set(get)));
            if mode != "custom" {
                return None;
            }
        }
        _ => return None,
    }
    let diameter = tool["diameter"]
        .as_f64()
        .filter(|diameter| *diameter > 0.0)?;
    Some(DefaultLead::Arc(Leads::default_radius(diameter / 2.0)))
}

/// The end of a cut a lead belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadEnd {
    In,
    Out,
}

/// A lead that did not go in as set: what the pass used instead and what was
/// in the way of the lead it was offered first.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct LeadOutcome {
    /// Operation-local pass ID.
    pub pass: u32,
    pub end: LeadEnd,
    /// The lead the pass took: a later or shorter candidate, or none.
    pub used: LeadSelection,
    pub blocked: LeadBlock,
    /// What was in the way of that first lead, when the linker could tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obstacle: Option<LeadObstacle>,
    /// Where this end of the pass is, in the part frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point3>,
}

/// The leads that did not go in as set, from the linker's record of the plan.
/// A lead goes in as set when it is one of the first `as_set` styles of its
/// end, whole, on either side of the cut. A pass that brings its own entry
/// has none.
pub(crate) fn outcomes_except(pieces: &[PieceLinkReport], as_set: [usize; 2]) -> Vec<LeadOutcome> {
    pieces
        .iter()
        .flat_map(|piece| {
            [
                (
                    LeadEnd::In,
                    piece.lead_in,
                    piece.lead_in_blocked,
                    piece.lead_in_obstacle,
                    piece.lead_in_at,
                ),
                (
                    LeadEnd::Out,
                    piece.lead_out,
                    piece.lead_out_blocked,
                    piece.lead_out_obstacle,
                    piece.lead_out_at,
                ),
            ]
            .map(|(end, used, blocked, obstacle, at)| {
                let as_set = as_set[usize::from(end == LeadEnd::Out)];
                // The lead as set, lifted or not, is the first style.
                let used = match used {
                    LeadSelection::Style { index, scale } if index < as_set => {
                        if scale == 1.0 {
                            return None;
                        }
                        LeadSelection::Style { index: 0, scale }
                    }
                    used => used,
                };
                Some(LeadOutcome {
                    pass: piece.pass_id,
                    end,
                    used,
                    blocked: blocked?,
                    obstacle,
                    at,
                })
            })
        })
        .flatten()
        .collect()
}

/// One plain line for each end of the cut whose lead did not go in as set:
/// how many passes took a shorter lead, a different one or none, where the
/// first of them is in the setup frame `to_setup` gives, and what was in
/// the way of its lead.
pub(crate) fn outcome_notes(
    outcomes: &[LeadOutcome],
    to_setup: Option<&dyn Fn([f64; 3]) -> [f64; 3]>,
) -> Vec<String> {
    [(LeadEnd::In, "Lead-in"), (LeadEnd::Out, "Lead-out")]
        .into_iter()
        .filter_map(|(end, name)| {
            let changed: Vec<_> = outcomes.iter().filter(|lead| lead.end == end).collect();
            let first = changed.first()?;
            let count =
                |want: fn(LeadSelection) -> bool| changed.iter().filter(|l| want(l.used)).count();
            let shorter = count(|used| matches!(used, LeadSelection::Style { index: 0, .. }));
            let different =
                count(|used| matches!(used, LeadSelection::Style { index, .. } if index > 0));
            let none = changed.len() - shorter - different;
            let parts: Vec<_> = [
                (shorter, "a shorter lead"),
                (different, "a different lead"),
                (none, "no lead"),
            ]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, what)| format!("{count} with {what}"))
            .collect();
            let why = match (first.blocked, first.obstacle) {
                (LeadBlock::Start, Some(LeadObstacle::Stock)) => {
                    "The outer end of the lead would start in stock."
                }
                (LeadBlock::Start, _) => "The outer end of the lead is not in clear air.",
                (LeadBlock::Path, Some(LeadObstacle::Stock)) => "Stock is in the way of the lead.",
                (LeadBlock::Path, Some(LeadObstacle::Part)) => "The lead would cut into the part.",
                (LeadBlock::Path, Some(LeadObstacle::Workholding)) => {
                    "The workholding is in the way of the lead."
                }
                (LeadBlock::Path, Some(LeadObstacle::Holder)) => {
                    "The tool's shank or holder would meet stock or the part on the lead."
                }
                (LeadBlock::Path, Some(LeadObstacle::Machine)) => {
                    "A machine body is in the way of the lead."
                }
                (LeadBlock::Path, Some(LeadObstacle::AvoidZone)) => {
                    "An avoid zone is in the way of the lead."
                }
                (LeadBlock::Path, Some(LeadObstacle::Unknown) | None) => {
                    "Stock, the part or the workholding is in the way of the lead."
                }
                (LeadBlock::Approach, _) => "The tool has no clear way to or from the lead.",
            };
            let count = changed.len();
            let place = first
                .at
                .zip(to_setup)
                .map(|(at, to_setup)| {
                    // Two decimals, without a negative zero.
                    let [x, y, z] =
                        to_setup(at.to_array()).map(|v| (v * 100.0).round() / 100.0 + 0.0);
                    let which = if count == 1 { "" } else { "the first " };
                    format!(", {which}near setup X{x:.2}, Y{y:.2}, Z{z:.2} mm")
                })
                .unwrap_or_default();
            Some(format!(
                "{name} did not fit as set on {count} {}{place}: {}. {why}",
                if count == 1 { "pass" } else { "passes" },
                parts.join(", "),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(settings: Value) -> Result<Leads, String> {
        Leads::read(|key| settings.get(key), 1.5)
    }

    #[test]
    fn unset_block_is_a_quarter_arc_of_the_default_radius_at_both_ends() {
        let arc = LeadShape {
            radius: 1.5,
            sweep: std::f64::consts::FRAC_PI_2,
            line_length: 0.0,
            perpendicular: false,
            vertical_radius: 0.0,
        };
        assert_eq!(
            read(json!({})).unwrap(),
            Leads {
                lead_in: Some(arc),
                lead_out: Some(arc),
                overlap: 0.0,
            }
        );
    }

    // The lead a toolpath takes before its lead is set: a cutter-sized arc
    // on a wall finish and a profile, and under wear compensation a straight
    // line until any part of the lead is set. Other kinds have none.
    #[test]
    fn default_lead_is_the_arc_or_the_wear_line_the_planner_takes() {
        let op = |kind: &str, overrides: Value| -> Operation {
            serde_json::from_value(json!({"kind": kind, "overrides": overrides})).unwrap()
        };
        let tool = json!({"diameter": 6.0});
        let arc = Some(DefaultLead::Arc(1.5));
        for (operation, expected) in [
            (op("outside_profile", json!({})), arc),
            (
                op("outside_profile", json!({"compensation": "wear"})),
                Some(DefaultLead::WearLine),
            ),
            (
                op(
                    "outside_profile",
                    json!({"compensation": "wear", "lead_in_line_mm": 3.0}),
                ),
                arc,
            ),
            (op("flat_finish", json!({})), None),
        ] {
            assert_eq!(
                default_lead(&operation, &tool),
                expected,
                "{:?}",
                operation.overrides
            );
        }
    }

    #[test]
    fn lead_out_copies_the_lead_in_until_it_is_set_apart() {
        let settings = json!({
            "lead_in_radius_mm": 3.0, "lead_in_sweep_deg": 45.0, "lead_in_line_mm": 2.0,
            "lead_in_perpendicular": true, "lead_in_vertical_radius_mm": 1.0,
            "lead_out_radius_mm": 0.0, "lead_out_line_mm": 4.0, "lead_overlap_mm": 1.5,
        });
        let leads = read(settings.clone()).unwrap();
        let lead_in = LeadShape {
            radius: 3.0,
            sweep: 45.0_f64.to_radians(),
            line_length: 2.0,
            perpendicular: true,
            vertical_radius: 1.0,
        };
        assert_eq!(leads.lead_in, Some(lead_in));
        assert_eq!(leads.lead_out, Some(lead_in));
        assert_eq!(leads.overlap, 1.5);

        let mut apart = settings;
        apart["lead_out_different"] = json!(true);
        let leads = read(apart).unwrap();
        assert_eq!(leads.lead_in, Some(lead_in));
        assert_eq!(
            leads.lead_out,
            Some(LeadShape {
                radius: 0.0,
                sweep: std::f64::consts::FRAC_PI_2,
                line_length: 4.0,
                perpendicular: false,
                vertical_radius: 0.0,
            })
        );
    }

    #[test]
    fn zero_radius_and_line_is_no_lead_and_bad_values_are_named() {
        let none = read(json!({"lead_in_radius_mm": 0.0})).unwrap();
        assert_eq!((none.lead_in, none.lead_out), (None, None));
        for (settings, message) in [
            (
                json!({"lead_in_radius_mm": -1.0}),
                "Lead-in radius must be zero or more.",
            ),
            (
                json!({"lead_in_sweep_deg": 181.0}),
                "Lead-in sweep angle must be more than 0° and at most 180°.",
            ),
            (
                json!({"lead_out_different": true, "lead_out_line_mm": "long"}),
                "Lead-out line length must be zero or more.",
            ),
            (
                json!({"lead_overlap_mm": -0.5}),
                "Finishing overlap must be zero or more.",
            ),
            (
                json!({"lead_in_perpendicular": 1}),
                "Lead-in perpendicular line must be on or off.",
            ),
        ] {
            assert_eq!(read(settings).unwrap_err(), message);
        }
    }

    #[test]
    fn leads_that_did_not_fit_are_named_in_one_line_per_end() {
        use chipwise_camcore::link::LinkKind;

        let piece = |lead_in, lead_in_blocked, lead_out, lead_out_blocked| PieceLinkReport {
            piece_index: 0,
            pass_id: 0,
            reversed: false,
            incoming: LinkKind::Start,
            lead_in,
            lead_out,
            entry: None,
            lead_in_blocked,
            lead_out_blocked,
            lead_in_obstacle: lead_in_blocked
                .filter(|block| *block == LeadBlock::Path)
                .map(|_| LeadObstacle::Workholding),
            lead_out_obstacle: None,
            lead_in_at: lead_in_blocked.map(|_| Point3::new(1.0, 2.0, -4.0)),
            lead_out_at: lead_out_blocked.map(|_| Point3::new(5.0, 2.0, -4.0)),
        };
        let style = |index, scale| LeadSelection::Style { index, scale };
        let full = style(0, 1.0);
        // Every lead as set, and a pass that brings its own entry: nothing to say.
        assert!(
            outcomes_except(
                &[
                    piece(full, None, full, None),
                    piece(LeadSelection::None, None, LeadSelection::None, None),
                    // The first side of the cut was blocked; the other took it whole.
                    piece(full, Some(LeadBlock::Path), full, None),
                ],
                [1, 1]
            )
            .is_empty()
        );
        let pieces = [
            piece(full, None, full, None),
            piece(style(0, 0.5), Some(LeadBlock::Path), full, None),
            piece(style(1, 1.0), Some(LeadBlock::Start), full, None),
            piece(
                LeadSelection::None,
                Some(LeadBlock::Path),
                LeadSelection::Axial,
                Some(LeadBlock::Approach),
            ),
        ];
        let changed = outcomes_except(&pieces, [1, 1]);
        assert_eq!(changed.len(), 4);
        // Where the second lead in is the first lifted on a vertical arc, it
        // is the lead as set, and a shortened one is a shorter lead.
        let lifted = outcomes_except(
            &[
                piece(style(1, 1.0), Some(LeadBlock::Start), full, None),
                piece(style(1, 0.25), Some(LeadBlock::Start), full, None),
                piece(style(2, 1.0), Some(LeadBlock::Start), full, None),
            ],
            [2, 1],
        );
        assert_eq!(
            lifted.iter().map(|lead| lead.used).collect::<Vec<_>>(),
            [style(0, 0.25), style(2, 1.0)]
        );
        assert_eq!(
            changed[0],
            LeadOutcome {
                pass: 0,
                end: LeadEnd::In,
                used: style(0, 0.5),
                blocked: LeadBlock::Path,
                obstacle: Some(LeadObstacle::Workholding),
                at: Some(Point3::new(1.0, 2.0, -4.0)),
            }
        );
        // Places are in the setup frame: here the setup's origin is 10 mm
        // up in the part frame.
        let to_setup = |[x, y, z]: [f64; 3]| [x, y, z - 10.0];
        assert_eq!(
            outcome_notes(&changed, Some(&to_setup)),
            [
                "Lead-in did not fit as set on 3 passes, the first near setup X1.00, Y2.00, Z-14.00 mm: 1 with a shorter lead, 1 with a different lead, 1 with no lead. The workholding is in the way of the lead.",
                "Lead-out did not fit as set on 1 pass, near setup X5.00, Y2.00, Z-14.00 mm: 1 with no lead. The tool has no clear way to or from the lead.",
            ]
        );
        // Without a setup there is no place to give.
        assert_eq!(
            outcome_notes(&changed[2..], None),
            [
                "Lead-in did not fit as set on 1 pass: 1 with no lead. The workholding is in the way of the lead.",
                "Lead-out did not fit as set on 1 pass: 1 with no lead. The tool has no clear way to or from the lead.",
            ]
        );
    }
}
