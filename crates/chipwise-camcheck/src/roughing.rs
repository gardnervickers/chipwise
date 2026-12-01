//! Direction and air-cut evidence from time-ordered stock engagement probes.

use std::{f64::consts::PI, sync::LazyLock};

use chipwise_geom::{Point3, Vec3};
use chipwise_toolpath::{MoveKind, SpindleDirection};
use serde::{Deserialize, Serialize};

use crate::{
    gate::{Gate, Location},
    posted::PostedReplay,
    sweep::MoveOrigin,
};

/// Material side, viewed along the tool axis from spindle toward tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialSide {
    /// Stock lies left of the cutter's travel.
    Left,
    /// Stock lies right of the cutter's travel.
    Right,
}

impl MaterialSide {
    /// Stock side for the requested milling and spindle directions.
    pub fn for_milling(climb: bool, spindle: SpindleDirection) -> Self {
        if climb == (spindle == SpindleDirection::Cw) {
            Self::Right
        } else {
            Self::Left
        }
    }
}

/// One-degree angular samples in the leading half of the cutter perimeter.
#[derive(Clone, Copy, Debug, Default)]
pub struct LeadingContact {
    /// Angular engagement left of the travel heading, in degrees.
    pub left: u8,
    /// Angular engagement right of the travel heading, in degrees.
    pub right: u8,
}

impl LeadingContact {
    /// Angular engagement on both sides of the travel heading, in degrees.
    pub fn total(self) -> u8 {
        self.left + self.right
    }
}

static LEADING_ARC: LazyLock<[(f64, f64); 180]> =
    LazyLock::new(|| std::array::from_fn(|i| ((i as f64 + 0.5) * PI / 180.0 - PI / 2.0).sin_cos()));

/// Probe the forward half of the flute at a pose. The predicate must query
/// stock surviving strictly before the pose time at the supplied radial unit
/// vector. Heading and tool axis must be perpendicular unit vectors.
pub fn leading_contact(
    heading: Vec3,
    axis: Vec3,
    mut material: impl FnMut(Vec3) -> bool,
) -> LeadingContact {
    let left = axis.cross(heading);
    let mut contact = LeadingContact::default();
    for &(sin, cos) in LEADING_ARC.iter() {
        if material(cos * heading + sin * left) {
            if sin > 0.0 {
                contact.left += 1;
            } else {
                contact.right += 1;
            }
        }
    }
    contact
}

/// Per-move sampled evidence before reducing to operation totals.
#[derive(Default)]
pub struct MoveEngagement {
    distance_mm: f64,
    time_s: f64,
    air_mm: f64,
    air_s: f64,
    balanced_mm: f64,
    substantially_balanced_mm: f64,
    wrong_mm: f64,
    wrong_tip: Option<Point3>,
    engaged_tip: Option<Point3>,
}

impl MoveEngagement {
    /// Record one midpoint probe weighted by its representative path length
    /// and duration. A side difference of 2 degrees or less is unresolved by
    /// the angular grid and counted separately as balanced engagement.
    pub fn observe(
        &mut self,
        contact: LeadingContact,
        expected: MaterialSide,
        tip: Point3,
        length_mm: f64,
        duration_s: f64,
    ) {
        self.distance_mm += length_mm;
        self.time_s += duration_s;
        if contact.total() == 0 {
            self.air_mm += length_mm;
            self.air_s += duration_s;
            return;
        }
        self.engaged_tip.get_or_insert(tip);
        let right_minus_left = i16::from(contact.right) - i16::from(contact.left);
        let advantage = match expected {
            MaterialSide::Left => -right_minus_left,
            MaterialSide::Right => right_minus_left,
        };
        if advantage.abs() <= 2 {
            self.balanced_mm += length_mm;
            if contact.total() > 4 {
                self.substantially_balanced_mm += length_mm;
            }
        } else if advantage < 0 {
            self.wrong_mm += length_mm;
            self.wrong_tip.get_or_insert(tip);
        }
    }
}

/// Time and length evidence for posted roughing of a flat-cutter operation.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct CuttingQuality {
    /// Total feed-rate cutting distance, in millimetres.
    pub cut_distance_mm: f64,
    /// Total feed-rate cutting time, in seconds.
    pub cut_time_s: f64,
    /// Cutting-feed distance with zero sampled engagement, in millimetres.
    pub air_cut_distance_mm: f64,
    /// Cutting-feed time with zero sampled engagement, in seconds.
    pub air_cut_time_s: f64,
    /// Number of cutting moves with some sampled engagement.
    pub engaged_cut_moves: usize,
    /// Number of cutting moves with some wrong-direction engagement.
    pub wrong_direction_moves: usize,
    /// Sample-weighted length cutting against the requested direction.
    pub wrong_direction_mm: f64,
    /// Sample-weighted length with balanced or unresolved side engagement.
    pub balanced_engagement_mm: f64,
    /// Balanced length with more than four degrees of total engagement.
    pub substantially_balanced_engagement_mm: f64,
    /// Number of fed links with detectable material engagement.
    pub engaged_link_moves: usize,
    /// Sample-weighted length of fed links with detectable engagement.
    pub engaged_link_mm: f64,
    /// First sampled point where a fed link contacts stock.
    pub engaged_link_location: Option<Location>,
    /// First sampled point cutting in the wrong direction.
    pub wrong_direction_location: Option<Location>,
}

impl CuttingQuality {
    /// Reduce midpoint samples of one posted move.
    pub fn record(&mut self, origin: &MoveOrigin, evidence: MoveEngagement) {
        let engaged_mm = evidence.distance_mm - evidence.air_mm;
        if origin.kind == MoveKind::Link {
            self.engaged_link_moves += usize::from(engaged_mm > 1e-7);
            self.engaged_link_mm += engaged_mm;
            if let Some(tip) = evidence.engaged_tip {
                self.engaged_link_location
                    .get_or_insert_with(|| Location::from_origin(origin, tip));
            }
            return;
        }
        self.cut_distance_mm += evidence.distance_mm;
        self.cut_time_s += evidence.time_s;
        self.air_cut_distance_mm += evidence.air_mm;
        self.air_cut_time_s += evidence.air_s;
        self.engaged_cut_moves += usize::from(engaged_mm > 1e-7);
        self.wrong_direction_moves += usize::from(evidence.wrong_tip.is_some());
        self.wrong_direction_mm += evidence.wrong_mm;
        self.balanced_engagement_mm += evidence.balanced_mm;
        self.substantially_balanced_engagement_mm += evidence.substantially_balanced_mm;
        if let Some(tip) = evidence.wrong_tip {
            self.wrong_direction_location
                .get_or_insert_with(|| Location::from_origin(origin, tip));
        }
    }

    /// Fraction of measured cutting-feed time without engagement.
    pub fn air_cut_fraction(&self) -> Option<f64> {
        (self.cut_time_s > 0.0).then(|| self.air_cut_time_s / self.cut_time_s)
    }

    /// Fraction of measured cutting-feed distance without engagement.
    pub fn air_cut_distance_fraction(&self) -> Option<f64> {
        (self.cut_distance_mm > 0.0).then(|| self.air_cut_distance_mm / self.cut_distance_mm)
    }

    /// Gate the measured wrong-direction length with a small path tolerance.
    pub fn direction_gate(&self) -> Gate {
        Gate::at_most(
            "cut-direction",
            "wrong_direction_mm",
            (self.engaged_cut_moves > 0).then_some(self.wrong_direction_mm),
            0.05,
            self.wrong_direction_location.clone(),
        )
    }

    /// Gate the measured fraction of cutting-feed time spent in air.
    pub fn air_gate(&self, limit: f64) -> Gate {
        Gate::at_most(
            "air-cutting",
            "air_cut_fraction",
            self.air_cut_fraction(),
            limit,
            None,
        )
    }

    /// Gate zero-engagement travel independently of feed-rate differences.
    pub fn air_distance_gate(&self, limit: f64) -> Gate {
        Gate::at_most(
            "air-cutting-distance",
            "air_cut_distance_fraction",
            self.air_cut_distance_fraction(),
            limit,
            None,
        )
    }

    /// Gate link engagement independently of the link's travel direction.
    pub fn link_gate(&self) -> Gate {
        Gate::at_most(
            "link-through-stock",
            "engaged_link_mm",
            Some(self.engaged_link_mm),
            0.05,
            self.engaged_link_location.clone(),
        )
    }
}

/// Mutually exclusive contributions to achieved cycle time in posted replay.
#[derive(Debug, Default, Serialize)]
pub struct CycleSplit {
    /// Cutting and lead feed time in seconds.
    pub cutting_s: f64,
    /// Fed reposition and retract time in seconds.
    pub fed_links_s: f64,
    /// Rapid time in seconds.
    pub rapid_s: f64,
    /// Ramp and plunge time in seconds.
    pub entry_s: f64,
    /// Time outside motion, such as machine events.
    pub other_s: f64,
}

impl CycleSplit {
    /// Summarize decoded time by provenance, giving rapid commands priority.
    pub fn measure(replay: &PostedReplay) -> Self {
        let motion = &replay.sweep.motion;
        let mut split = Self::default();
        for ((origin, timed), &rapid) in motion
            .origins
            .iter()
            .zip(&motion.moves)
            .zip(&replay.commanded_rapid)
        {
            let duration = timed.t1 - timed.t0;
            let bucket = if rapid {
                &mut split.rapid_s
            } else {
                match origin.kind {
                    MoveKind::Cut | MoveKind::Lead => &mut split.cutting_s,
                    MoveKind::Ramp | MoveKind::Plunge => &mut split.entry_s,
                    MoveKind::Link | MoveKind::Rapid | MoveKind::Retract => &mut split.fed_links_s,
                }
            };
            *bucket += duration;
        }
        split.other_s = (motion.cycle_time_s
            - split.cutting_s
            - split.fed_links_s
            - split.rapid_s
            - split.entry_s)
            .max(0.0);
        split
    }
}
