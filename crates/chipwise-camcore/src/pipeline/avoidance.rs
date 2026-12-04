//! A record of where planning answered a collision, and how.

use chipwise_contact::PoseReport;
use chipwise_cutter::ComponentKind;
use chipwise_geom::Point3;
use serde::{Deserialize, Serialize};

use super::PoseHit;
use crate::axis::ObstacleKind;

/// How the planner answered a blocked stretch of a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AvoidanceAction {
    /// The tool axis moved away from its policy direction.
    Tilted,
    /// The tool withdrew along its axis and left material.
    Lifted,
    /// The stretch was removed from the path and left uncut.
    Trimmed,
}

/// One contiguous stretch of a pass where a collision changed the path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Avoidance {
    /// Stable ID of the pattern pass.
    pub pass: u32,
    /// What the planner did.
    pub action: AvoidanceAction,
    /// What was in the way, when a pose check identified it. A chord that
    /// could not be certified between two clear poses has no witness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obstacle: Option<ObstacleKind>,
    /// Scene obstacle or machine body name. Empty when unknown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub obstacle_name: String,
    /// The moving machine body or joint, for machine findings.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub machine_body: String,
    /// Tool component that supplied the witness, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<ComponentKind>,
    /// Programmed tip at the first affected sample, in the part frame.
    pub start: Point3,
    /// Programmed tip at the last affected sample.
    pub end: Point3,
    /// Affected samples.
    pub samples: usize,
    /// Programmed path length in mm arriving at the affected samples.
    pub length_mm: f64,
    /// Largest departure from the located axis, in radians.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_tilt_rad: f64,
    /// Largest axial withdrawal, in mm.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_lift_mm: f64,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// What blocked a sample, from the checks that ran there.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Blame {
    obstacle: Option<ObstacleKind>,
    obstacle_name: String,
    machine_body: String,
    component: Option<ComponentKind>,
}

impl Blame {
    /// Same precedence as the recovery's reported obstacle: an avoid zone,
    /// then the worst failing assembly margin, then a cutting gouge, then
    /// the machine.
    pub fn at_pose(
        avoid: bool,
        report: &PoseReport,
        machine: Option<&PoseHit>,
        gouge_tolerance: f64,
    ) -> Self {
        if avoid {
            return Self {
                obstacle: Some(ObstacleKind::Avoid),
                ..Self::default()
            };
        }
        if let Some(hit) = report
            .clearance
            .worst
            .as_ref()
            .filter(|hit| hit.margin < 0.0)
        {
            return Self {
                obstacle: Some(hit.obstacle_kind.into()),
                obstacle_name: hit.obstacle_name.clone(),
                machine_body: String::new(),
                component: Some(hit.tool_component),
            };
        }
        if report.gouge.lower_bound < -gouge_tolerance {
            return Self {
                obstacle: Some(ObstacleKind::Part),
                component: Some(ComponentKind::Cutter),
                ..Self::default()
            };
        }
        machine.map_or_else(Self::default, Self::machine)
    }

    pub fn machine(hit: &PoseHit) -> Self {
        Self {
            obstacle: Some(ObstacleKind::Machine),
            obstacle_name: hit.second.clone(),
            machine_body: hit.first.clone(),
            component: None,
        }
    }
}

/// Collects one pass's stretches in sample order.
#[derive(Default)]
pub(super) struct Ledger {
    entries: Vec<Avoidance>,
    // Located sample index of the last entry's final sample.
    last: Option<usize>,
}

pub(super) struct Note {
    pub sample: usize,
    pub action: AvoidanceAction,
    pub blame: Blame,
    pub tip: Point3,
    pub incoming_mm: f64,
    pub tilt_rad: f64,
    pub lift_mm: f64,
}

impl Ledger {
    pub fn note(&mut self, pass: u32, note: Note) {
        let Note {
            sample,
            action,
            blame,
            tip,
            incoming_mm,
            tilt_rad,
            lift_mm,
        } = note;
        let adjacent = self
            .last
            .is_some_and(|last| sample == last || sample == last + 1);
        self.last = Some(sample);
        if adjacent
            && let Some(entry) = self.entries.last_mut()
            && entry.action == action
            && entry.obstacle == blame.obstacle
            && entry.obstacle_name == blame.obstacle_name
            && entry.machine_body == blame.machine_body
        {
            entry.end = tip;
            entry.samples += 1;
            entry.length_mm += incoming_mm;
            entry.max_tilt_rad = entry.max_tilt_rad.max(tilt_rad);
            entry.max_lift_mm = entry.max_lift_mm.max(lift_mm);
            entry.component = entry.component.or(blame.component);
            return;
        }
        self.entries.push(Avoidance {
            pass,
            action,
            obstacle: blame.obstacle,
            obstacle_name: blame.obstacle_name,
            machine_body: blame.machine_body,
            component: blame.component,
            start: tip,
            end: tip,
            samples: 1,
            length_mm: incoming_mm,
            max_tilt_rad: tilt_rad,
            max_lift_mm: lift_mm,
        });
    }

    pub fn finish(self) -> Vec<Avoidance> {
        self.entries
    }
}
