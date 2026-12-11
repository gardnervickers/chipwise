//! Threads the job did not cut, as findings.
//!
//! A thread is not in the part's faces: the model has the tap drill's hole.
//! Whether it was cut is read from the stock the job's last program leaves
//! around each hole the part means to be threaded. It is a note, never a
//! warning or a hold: the hole may be meant plain. Stock left on the part's
//! faces is not judged at all (Gardner, 2026-12-10): the stock view shows
//! it.

use chipwise_finding::{Body, Class, Finding, Point, Severity, code};
use chipwise_sim::verdict::Simulation;

use crate::{Context, at};

fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

/// A hole meant to be threaded, in the stock's frame.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ThreadedHole {
    /// A face of the hole.
    pub face: usize,
    /// Such as `M5×0.8`.
    pub designation: String,
    /// The centre of the hole's opening and the unit direction into it.
    pub mouth: Point,
    pub axis: Point,
    /// The modelled hole's radius and the thread's major radius, in mm.
    pub radius: f64,
    pub major_radius: f64,
    /// Usable thread length from the opening, in mm.
    pub depth: f64,
}

/// One note for each hole whose thread was not cut
/// ([code::THREAD_NOT_CUT]). A tap or a thread mill takes the material
/// between the hole's wall and the thread's major diameter; where the final
/// stock still has it at three quarters of the points looked at, halfway
/// out and at a third and two thirds of the thread's length, no thread was
/// cut. This reads the stock alone: which toolpaths the job has plays no
/// part.
pub fn threads_not_cut(
    stock: &Simulation,
    context: &Context<'_>,
    holes: &[ThreadedHole],
) -> Vec<Finding> {
    const AROUND: usize = 8;
    holes
        .iter()
        .filter(|hole| {
            // Two unit directions across the hole.
            let least = (0..3)
                .min_by(|a, b| hole.axis[*a].abs().total_cmp(&hole.axis[*b].abs()))
                .expect("three axes");
            let mut u = [0.0; 3];
            u[least] = 1.0;
            let shadow = dot(u, hole.axis);
            let u: Point = std::array::from_fn(|i| u[i] - shadow * hole.axis[i]);
            let norm = dot(u, u).sqrt();
            let u = u.map(|value| value / norm);
            let v = [
                hole.axis[1] * u[2] - hole.axis[2] * u[1],
                hole.axis[2] * u[0] - hole.axis[0] * u[2],
                hole.axis[0] * u[1] - hole.axis[1] * u[0],
            ];
            let out = (hole.radius + hole.major_radius) / 2.0;
            let standing = [1.0 / 3.0, 2.0 / 3.0]
                .into_iter()
                .flat_map(|along| (0..AROUND).map(move |step| (along, step)))
                .filter(|(along, step)| {
                    let angle = (*step as f64 + 0.5) * std::f64::consts::TAU / AROUND as f64;
                    let (sin, cos) = chipwise_trig::sin_cos(angle);
                    let point: Point = std::array::from_fn(|i| {
                        hole.mouth[i]
                            + along * hole.depth * hole.axis[i]
                            + out * (cos * u[i] + sin * v[i])
                    });
                    stock.contains(point, f64::INFINITY)
                })
                .count();
            standing * 4 >= 2 * AROUND * 3
        })
        .map(|hole| Finding {
            at: at(hole.mouth),
            face: Some(hole.face),
            body: Some(Body::Stock),
            detail: Some(hole.designation.clone()),
            fingerprint: Some(format!("thread:{}", hole.face)),
            ..context.finding(code::THREAD_NOT_CUT, Class::Skipped, Severity::Note)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chipwise_dexel::{
        stock::{PoseMove, Settings, StockShape},
        tool::{Tool, ToolKind},
    };
    use chipwise_kinematics::Pose;
    use chipwise_sim::verdict::simulate_poses;

    use super::*;

    const UP: Point = [0.0, 0.0, 1.0];
    const HEIGHT: f64 = 6.0;

    /// A 20 x 20 x 6 blank with one 2 mm cutter plunged 4 mm deep at
    /// (16, 16): the material a thread of 2 mm major diameter needs gone.
    fn plunged() -> Simulation {
        let tools = BTreeMap::from([(
            1,
            Tool {
                id: "T1".into(),
                number: 1,
                kind: ToolKind::Flat,
                diameter: 2.0,
                corner_radius: 0.0,
                flute_length: 10.0,
                stickout: 20.0,
                gauge_length: None,
                shank_diameter: 2.0,
                holder: vec![],
                tip_angle: 118.0,
                tip_diameter: 0.0,
                neck_diameter: None,
                neck_length: None,
                revolved: None,
            },
        )]);
        let plunge = PoseMove {
            from: Pose {
                axis: UP,
                tip: [16.0, 16.0, HEIGHT + 2.0],
            },
            to: Pose {
                axis: UP,
                tip: [16.0, 16.0, HEIGHT - 4.0],
            },
            rapid: false,
            tool: Some(1),
            op: Some(0),
            line: 10,
            t0: 0.0,
            t1: 1.0,
        };
        let blank = StockShape::Box {
            min: [0.0; 3],
            max: [20.0, 20.0, HEIGHT],
        };
        let settings = Settings {
            spacing: Some(0.25),
            finish_tolerance: 0.05,
        };
        simulate_poses(&[plunge], blank, &tools, None, settings).unwrap()
    }

    /// A thread is read from the stock, not from what toolpaths there were:
    /// where the material between a hole's wall and its thread's major
    /// diameter still stands, the hole is not threaded; where a cutter took
    /// it, it is.
    #[test]
    fn a_thread_is_cut_where_the_stock_beyond_the_hole_wall_is_gone() {
        let stock = plunged();
        let context = Context {
            setup: Some("top"),
            ops: &[],
            tolerance: 0.05,
            mesh_deflection: 0.0,
            excess: false,
        };
        let hole = |face: usize, x: f64, y: f64| ThreadedHole {
            face,
            designation: "M2×0.4".into(),
            mouth: [x, y, HEIGHT],
            axis: [0.0, 0.0, -1.0],
            radius: 0.8,
            major_radius: 1.0,
            depth: 3.0,
        };
        // One in solid stock, one where the cutter went.
        let holes = [hole(1, 5.0, 5.0), hole(2, 16.0, 16.0)];
        let left = threads_not_cut(&stock, &context, &holes);
        let [thread] = left.as_slice() else {
            panic!("{left:?}");
        };
        assert_eq!(thread.code, code::THREAD_NOT_CUT);
        assert_eq!(thread.face, Some(1));
        assert_eq!(thread.severity, Severity::Note);
        assert_eq!(thread.text(), "M2×0.4 hole is not threaded");
        assert_eq!(crate::kind(thread), "left");
    }
}
