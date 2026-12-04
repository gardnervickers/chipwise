//! Apply a removal-free connection to the motion assembler's travel state.

use crate::clearance::ClearedColumns;

use super::{Connections, EPS, Lift, MoveKind, PathPoint, append};
use crate::plan::link::choice;

#[derive(serde::Serialize)]
pub(super) struct Receipt {
    source_chord: usize,
    first_chord: usize,
    last_chord: usize,
    kind: choice::Kind,
    fed_air_mm: f64,
    previous_seconds: f64,
    seconds: f64,
}

pub(super) struct ConnectionCheckpoint {
    path_len: usize,
    pub(super) seconds: f64,
    fed: usize,
    rapid: usize,
    lower_shelves: usize,
    regular_returns: usize,
    lifts: usize,
    boundary: usize,
    choices: usize,
}

pub(super) fn connect(
    connections: &mut Connections<'_>,
    output: &mut Vec<PathPoint>,
    target: PathPoint,
    stock: &ClearedColumns,
    source_chord: usize,
) -> bool {
    let saved = connections
        .link_choice
        .unwrap_or_else(choice::enabled)
        .then(|| connections.checkpoint(output));
    let connected = connections.choose_connection(output, target, stock, source_chord);
    if connected && let Some(saved) = saved {
        connections.improve_floor_connection(output, target, stock, source_chord, saved);
    }
    connected
}

impl Connections<'_> {
    pub(super) fn checkpoint(&self, output: &[PathPoint]) -> ConnectionCheckpoint {
        ConnectionCheckpoint {
            path_len: output.len(),
            seconds: self.seconds,
            fed: self.fed,
            rapid: self.rapid,
            lower_shelves: self.lower_shelves,
            regular_returns: self.regular_returns,
            lifts: self.lifts.len(),
            boundary: self.boundary_fed_chords.len(),
            choices: self.link_choices.len(),
        }
    }

    pub(super) fn restore(&mut self, output: &mut Vec<PathPoint>, saved: &ConnectionCheckpoint) {
        output.truncate(saved.path_len);
        self.seconds = saved.seconds;
        self.fed = saved.fed;
        self.rapid = saved.rapid;
        self.lower_shelves = saved.lower_shelves;
        self.regular_returns = saved.regular_returns;
        self.lifts.truncate(saved.lifts);
        self.boundary_fed_chords.truncate(saved.boundary);
        self.link_choices.truncate(saved.choices);
    }

    fn improve_floor_connection(
        &mut self,
        output: &mut Vec<PathPoint>,
        target: PathPoint,
        stock: &crate::clearance::ClearedColumns,
        source_chord: usize,
        saved: ConnectionCheckpoint,
    ) {
        let previous_seconds = self.seconds - saved.seconds;
        if previous_seconds <= EPS {
            return;
        }
        let from = output[saved.path_len - 1];
        let Some(section) = &self.travel_stock else {
            return;
        };
        let request = choice::Request {
            from,
            to: target,
            depth: self.depth,
            radius: self.radius,
            stock,
            section,
            domain: self.domain,
        };
        // The native adapter owns only planar proposals. A checked spike
        // lift remains in the replay receipt, but is a native pass break.
        let selected = if self.link_choice == Some(true) {
            choice::choose_with_policy(request, previous_seconds, false)
        } else {
            choice::choose(request, previous_seconds)
        };
        let Some(choice) = selected else {
            return;
        };
        let regular_returns = self.regular_returns;
        self.restore(output, &saved);
        self.regular_returns = regular_returns;
        self.seconds += choice.seconds;
        self.lower_shelves += usize::from(choice.lower_shelf);
        let first_chord = output.len();
        if choice.kind.stays_down() {
            let mut fed = false;
            let mut previous = from;
            for point in choice.points {
                if point.kind == MoveKind::Link {
                    fed = true;
                    if !stock.clear_link(previous.xy(), point.xy(), self.depth) {
                        self.boundary_fed_chords.push(output.len());
                    }
                }
                output.push(point);
                previous = point;
            }
            self.fed += usize::from(fed);
            self.rapid += usize::from(!fed);
        } else {
            let transit_z = choice
                .points
                .iter()
                .map(|p| p.z_chart_depth)
                .fold(from.z_chart_depth, f64::max);
            if transit_z > from.z_chart_depth + EPS {
                self.lifts.push(Lift {
                    source_chord,
                    from,
                    to: target,
                    transit_z,
                    reason: choice.kind.reason(),
                    failing_point: None,
                    stay_down_s: None,
                    lift_s: choice.seconds,
                });
            }
            append(output, choice.points);
        }
        self.link_choices.push(Receipt {
            source_chord,
            first_chord,
            last_chord: output.len() - 1,
            kind: choice.kind,
            fed_air_mm: choice.fed_air_mm,
            previous_seconds,
            seconds: choice.seconds,
        });
    }
}
