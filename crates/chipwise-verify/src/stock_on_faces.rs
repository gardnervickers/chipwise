//! Stock the job leaves on the part's faces, as findings.
//!
//! Stock left is a note, never a warning or a hold: the stock may be meant
//! (Gardner, 2026-12-10: "it might be that the user wanted it like that").
//! It is shown, on the part and in the job, and the job still reads ready.
//!
//! This is the one measure of whether the part is finished: the stock the
//! last program leaves, read along the replay's rays and counted for the
//! face it lies on ([Simulation::face_stock]). A face a finishing toolpath
//! owns may keep that toolpath's allowance; any other face may keep the
//! tolerance. What the cutter's own shape leaves is left out
//! ([Excused]): the round the finishing cutter leaves in a sharp inside
//! corner that runs along the tool, and the cone a drill's point leaves at
//! the bottom of a blind hole.

use std::sync::atomic::AtomicBool;

use chipwise_dexel::part::PartMesh;
use chipwise_finding::{Body, Class, Finding, Point, Severity, code};
use chipwise_sim::verdict::Simulation;

use crate::{Context, at};

/// Replayed curves are chords within 0.01 mm of the true path.
const REPLAY_CHORD_MM: f64 = 0.01;

/// A face must keep stock over this much of itself to be reported, in mm²,
/// or over this many ray spacings squared when the replay grid is coarser:
/// less is a speck at the grid's own resolution.
const MIN_AREA_MM2: f64 = 1.0;
const MIN_AREA_CELLS: f64 = 4.0;

/// The least area of stock on a face that is reported, in mm², at a replay
/// of this ray spacing. A face smaller than this cannot be judged.
pub fn least_area_mm2(resolution: f64) -> f64 {
    MIN_AREA_MM2.max(MIN_AREA_CELLS * resolution * resolution)
}

/// One note for each face too small for [stock_on_faces] to judge
/// ([code::FACE_UNRESOLVED]): stock on it would not be found, so it is not
/// known to be finished. `areas` are the part's faces with their areas in
/// mm², and `found` what [stock_on_faces] reported; a face with a finding
/// is judged.
pub fn unresolved_faces(
    stock: &Simulation,
    context: &Context<'_>,
    areas: impl IntoIterator<Item = (usize, f64)>,
    found: &[Finding],
) -> Vec<Finding> {
    let resolution = stock.resolution_mm();
    let least = least_area_mm2(resolution);
    areas
        .into_iter()
        .filter(|(face, area)| {
            *area < least && !found.iter().any(|finding| finding.face == Some(*face))
        })
        .map(|(face, area)| Finding {
            limit: Some(least),
            resolution: Some(resolution),
            face: Some(face),
            area_mm2: Some(area),
            fingerprint: Some(format!("face:{face}")),
            ..context.finding(code::FACE_UNRESOLVED, Class::Inconclusive, Severity::Note)
        })
        .collect()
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
/// part. A hole `found` already reports as keeping stock is left to that
/// finding.
pub fn threads_not_cut(
    stock: &Simulation,
    context: &Context<'_>,
    holes: &[ThreadedHole],
    found: &[Finding],
) -> Vec<Finding> {
    const AROUND: usize = 8;
    holes
        .iter()
        .filter(|hole| !found.iter().any(|finding| finding.face == Some(hole.face)))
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

/// The finishing toolpath that owns a face when the job ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish<'a> {
    /// ID of the finishing operation.
    pub op: &'a str,
    /// Stock it leaves on the face on purpose, in mm.
    pub allowance: f64,
}

/// A straight sharp inside corner of the part that runs along a tool axis,
/// in the stock's frame. A rotating cutter leaves its own radius there.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct InsideCorner {
    /// First endpoint in the final setup frame.
    pub from: Point,
    /// Second endpoint in the final setup frame.
    pub to: Point,
    /// Radius of the cutter that finished the corner's faces, in mm.
    pub radius: f64,
}

impl InsideCorner {
    fn distance(&self, point: Point) -> f64 {
        let along: Point = std::array::from_fn(|i| self.to[i] - self.from[i]);
        let offset: Point = std::array::from_fn(|i| point[i] - self.from[i]);
        let length_squared = dot(along, along);
        let t = if length_squared > 0.0 {
            (dot(offset, along) / length_squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let gap: Point = std::array::from_fn(|i| offset[i] - t * along[i]);
        dot(gap, gap).sqrt()
    }
}

/// The cone a drill's point leaves at the flat bottom of a blind hole, in
/// the stock's frame.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct DrillPoint {
    /// The centre of the hole's bottom.
    pub bottom: Point,
    /// Unit direction from the bottom towards the hole's opening.
    pub axis: Point,
    /// The drill's radius, in mm.
    pub radius: f64,
    /// Height of the drill's point, in mm.
    pub height: f64,
}

impl DrillPoint {
    /// The point of a drill of `radius` whose point angle is `angle_deg`
    /// (118 for a jobber drill), standing at `bottom` along `axis`.
    pub fn new(bottom: Point, axis: Point, radius: f64, angle_deg: f64) -> Self {
        Self {
            bottom,
            axis,
            radius,
            height: radius / chipwise_trig::tan((angle_deg / 2.0).to_radians()),
        }
    }

    fn holds(&self, point: Point, slack: f64) -> bool {
        let offset: Point = std::array::from_fn(|i| point[i] - self.bottom[i]);
        let up = dot(offset, self.axis);
        let across = (dot(offset, offset) - up * up).max(0.0).sqrt();
        (-slack..=self.height + slack).contains(&up) && across <= self.radius + slack
    }
}

/// Stock the shape of the cutter leaves, which no finding is made for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Excused<'a> {
    /// Sharp corners rounded by the finishing tool.
    pub corners: &'a [InsideCorner],
    /// Cones left at the bottoms of blind drilled holes.
    pub drill_points: &'a [DrillPoint],
}

fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

/// The part's edges that are [InsideCorner]s. `edges` are the polylines of
/// the edges between finished faces, each with the radius of the cutter that
/// finished them, and `axes` the unit tool axes of the job's setups, all in
/// the frame of `part`.
///
/// An edge is an inside corner when the part fills at least two thirds of
/// the space around its middle: a corner of 120° or sharper. Faces that
/// meet smoothly fill half.
pub fn inside_corners(
    part: &PartMesh,
    edges: impl IntoIterator<Item = (Vec<Point>, f64)>,
    axes: &[Point],
) -> Vec<InsideCorner> {
    const AROUND: usize = 12;
    const RADIUS_MM: f64 = 0.05;
    edges
        .into_iter()
        .filter_map(|(edge, radius)| {
            let (&from, &to) = (edge.first()?, edge.last()?);
            let along: Point = std::array::from_fn(|i| to[i] - from[i]);
            let length = dot(along, along).sqrt();
            if length < 4.0 * RADIUS_MM {
                return None;
            }
            let along = along.map(|value| value / length);
            if !axes.iter().any(|axis| dot(*axis, along).abs() > 0.999) {
                return None;
            }
            let corner = InsideCorner { from, to, radius };
            if edge.iter().any(|point| corner.distance(*point) > 1e-3) {
                return None;
            }
            // Two unit directions across the edge.
            let least = (0..3)
                .min_by(|a, b| along[*a].abs().total_cmp(&along[*b].abs()))
                .expect("three axes");
            let mut u = [0.0; 3];
            u[least] = 1.0;
            let shadow = dot(u, along);
            let u: Point = std::array::from_fn(|i| u[i] - shadow * along[i]);
            let norm = dot(u, u).sqrt();
            let u = u.map(|value| value / norm);
            let v = [
                along[1] * u[2] - along[2] * u[1],
                along[2] * u[0] - along[0] * u[2],
                along[0] * u[1] - along[1] * u[0],
            ];
            let middle: Point = std::array::from_fn(|i| (from[i] + to[i]) / 2.0);
            let filled = (0..AROUND)
                .filter(|step| {
                    // Off the directions of faces that meet at right angles.
                    let angle = (*step as f64 + 0.37) * std::f64::consts::TAU / AROUND as f64;
                    let (sin, cos) = chipwise_trig::sin_cos(angle);
                    let point: Point =
                        std::array::from_fn(|i| middle[i] + RADIUS_MM * (cos * u[i] + sin * v[i]));
                    part.contains_with_vertical(point, &part.crossings([point[0], point[1]]))
                        == Some(true)
                })
                .count();
            (filled * 3 >= AROUND * 2).then_some(corner)
        })
        .collect()
}

/// One finding for each face that keeps stock when the job's last program
/// ends ([code::STOCK_ON_FACE]), the thickest first. `stock` is the last
/// setup's, carried through every setup before it. `finish` names the
/// finishing toolpath that owns a face, if one does.
pub fn stock_on_faces<'a>(
    stock: &Simulation,
    context: &Context<'_>,
    finish: &(dyn Fn(usize) -> Option<Finish<'a>> + Sync),
    excused: Excused<'_>,
    canceled: &AtomicBool,
) -> Result<Vec<Finding>, String> {
    let slack = context.tolerance + context.mesh_deflection + REPLAY_CHORD_MM;
    let limit = |face| finish(face).map_or(0.0, |finish| finish.allowance) + slack;
    let resolution = stock.resolution_mm();
    let faces = stock.face_stock(
        limit,
        |point, _| {
            excused
                .drill_points
                .iter()
                .any(|drill| drill.holds(point, slack))
                || excused
                    .corners
                    .iter()
                    .any(|corner| corner.distance(point) <= corner.radius + slack)
        },
        canceled,
    )?;
    let least = least_area_mm2(resolution);
    let mut findings: Vec<_> = faces
        .into_iter()
        .filter(|face| face.area_mm2 >= least)
        .map(|face| Finding {
            op: finish(face.face).map(|finish| finish.op.to_owned()),
            at: at(face.at),
            observed: Some(face.max_mm),
            limit: Some(limit(face.face)),
            resolution: Some(resolution),
            face: Some(face.face),
            area_mm2: Some(face.area_mm2),
            body: Some(Body::Stock),
            fingerprint: Some(format!("face:{}", face.face)),
            ..context.finding(code::STOCK_ON_FACE, Class::Excess, Severity::Note)
        })
        .collect();
    findings.sort_by(|a, b| {
        b.observed
            .unwrap_or(0.0)
            .total_cmp(&a.observed.unwrap_or(0.0))
    });
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chipwise_dexel::{
        stock::{NEVER_CANCELED, PoseMove, Settings, StockShape},
        tool::{Tool, ToolKind},
    };
    use chipwise_kinematics::Pose;
    use chipwise_sim::verdict::simulate_poses;

    use super::*;

    const UP: Point = [0.0, 0.0, 1.0];
    const HEIGHT: f64 = 6.0;
    /// The faces of the notch: the wall along X at Y 10 and the wall along
    /// Y at X 10. They meet in a sharp inside corner at (10, 10).
    const WALL_AT_Y10: usize = 4;
    const WALL_AT_X10: usize = 5;

    /// An L-shaped prism 6 mm tall: a 20 x 20 square without the quarter
    /// beyond X 10, Y 10. One face number for each flat face.
    fn part() -> PartMesh {
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        let mut quad = |corners: [Point; 4], outward: Point, face: usize| {
            let base = positions.len() as u32;
            let [a, b, c, _] = corners;
            let (ab, ac): (Point, Point) = (
                std::array::from_fn(|i| b[i] - a[i]),
                std::array::from_fn(|i| c[i] - a[i]),
            );
            let normal = [
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ];
            positions.extend(corners);
            if dot(normal, outward) > 0.0 {
                triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 3]]);
            } else {
                triangles.extend([[base, base + 2, base + 1], [base, base + 3, base + 2]]);
            }
            faces.extend([face, face]);
        };
        let flat = |z: f64, [x0, y0, x1, y1]: [f64; 4]| {
            [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]]
        };
        let wall = |[x0, y0]: [f64; 2], [x1, y1]: [f64; 2]| {
            [
                [x0, y0, 0.0],
                [x1, y1, 0.0],
                [x1, y1, HEIGHT],
                [x0, y0, HEIGHT],
            ]
        };
        for rectangle in [[0.0, 0.0, 20.0, 10.0], [0.0, 10.0, 10.0, 20.0]] {
            quad(flat(0.0, rectangle), [0.0, 0.0, -1.0], 0);
            quad(flat(HEIGHT, rectangle), UP, 1);
        }
        quad(wall([0.0, 0.0], [20.0, 0.0]), [0.0, -1.0, 0.0], 2);
        quad(wall([20.0, 0.0], [20.0, 10.0]), [1.0, 0.0, 0.0], 3);
        quad(
            wall([20.0, 10.0], [10.0, 10.0]),
            [0.0, 1.0, 0.0],
            WALL_AT_Y10,
        );
        quad(
            wall([10.0, 10.0], [10.0, 20.0]),
            [1.0, 0.0, 0.0],
            WALL_AT_X10,
        );
        quad(wall([10.0, 20.0], [0.0, 20.0]), [0.0, 1.0, 0.0], 6);
        // Split where the two top rectangles meet, so the mesh is closed.
        quad(wall([0.0, 20.0], [0.0, 10.0]), [-1.0, 0.0, 0.0], 7);
        quad(wall([0.0, 10.0], [0.0, 0.0]), [-1.0, 0.0, 0.0], 7);
        PartMesh::with_face_ids(positions, triangles, faces).unwrap()
    }

    /// A 4 mm flat end mill.
    fn tools() -> BTreeMap<u32, Tool> {
        BTreeMap::from([(
            1,
            Tool {
                id: "T1".into(),
                number: 1,
                kind: ToolKind::Flat,
                diameter: 4.0,
                corner_radius: 0.0,
                flute_length: 10.0,
                stickout: 20.0,
                gauge_length: None,
                shank_diameter: 4.0,
                holder: vec![],
                tip_angle: 118.0,
                tip_diameter: 0.0,
                neck_diameter: None,
                neck_length: None,
                revolved: None,
            },
        )])
    }

    /// The square blank with the notch milled out at full depth by passes
    /// along X whose nearest stands `skin` off the wall at Y 10, and one
    /// pass flush along the wall at X 10.
    fn milled(skin: f64) -> Simulation {
        let rows = (0..8).map(|row| {
            let y = 12.0 + skin + 1.5 * row as f64;
            ([12.0, y, 0.0], [23.0, y, 0.0])
        });
        // One pass along the wall at X 10 takes the rows' cusps off it.
        let along_wall = ([12.0, 12.0 + skin, 0.0], [12.0, 23.0, 0.0]);
        let moves: Vec<_> = rows
            .chain([along_wall])
            .enumerate()
            .map(|(index, (from, to))| PoseMove {
                from: Pose {
                    axis: UP,
                    tip: from,
                },
                to: Pose { axis: UP, tip: to },
                rapid: false,
                tool: Some(1),
                op: Some(0),
                line: 10 + index,
                t0: index as f64,
                t1: index as f64 + 1.0,
            })
            .collect();
        let blank = StockShape::Box {
            min: [0.0; 3],
            max: [20.0, 20.0, HEIGHT],
        };
        let settings = Settings {
            spacing: Some(0.25),
            finish_tolerance: 0.05,
        };
        simulate_poses(&moves, blank, &tools(), Some(&part()), settings).unwrap()
    }

    fn corners() -> Vec<InsideCorner> {
        let edges = vec![
            // The notch's inside corner, finished with the 4 mm cutter.
            (vec![[10.0, 10.0, 0.0], [10.0, 10.0, HEIGHT]], 2.0),
            // An outside corner along the tool.
            (vec![[20.0, 0.0, 0.0], [20.0, 0.0, HEIGHT]], 2.0),
            // An edge across the tool: the foot of the notch wall.
            (vec![[10.0, 10.0, 0.0], [20.0, 10.0, 0.0]], 2.0),
        ];
        inside_corners(&part(), edges, &[UP])
    }

    fn findings(
        stock: &Simulation,
        finish: &(dyn Fn(usize) -> Option<Finish<'static>> + Sync),
        corners: &[InsideCorner],
    ) -> Vec<Finding> {
        let context = Context {
            setup: Some("top"),
            ops: &[],
            tolerance: 0.05,
            mesh_deflection: 0.0,
            excess: false,
        };
        let excused = Excused {
            corners,
            drill_points: &[],
        };
        stock_on_faces(stock, &context, finish, excused, &NEVER_CANCELED).unwrap()
    }

    fn wall_finish(allowance: f64) -> impl Fn(usize) -> Option<Finish<'static>> + Sync {
        move |face| {
            [WALL_AT_Y10, WALL_AT_X10]
                .contains(&face)
                .then_some(Finish {
                    op: "walls",
                    allowance,
                })
        }
    }

    #[test]
    fn only_a_sharp_inside_corner_along_the_tool_is_one() {
        assert_eq!(
            corners(),
            [InsideCorner {
                from: [10.0, 10.0, 0.0],
                to: [10.0, 10.0, HEIGHT],
                radius: 2.0,
            }]
        );
    }

    /// The cutter's own round in the sharp corner is all that is left: 0.59
    /// mm on the diagonal (2 mm x (1 - 1/sqrt 2)). The finish that cut the
    /// walls with that cutter left nothing undone.
    #[test]
    fn the_round_a_cutter_leaves_in_a_sharp_corner_is_not_stock_left() {
        let stock = milled(0.0);
        assert_eq!(findings(&stock, &wall_finish(0.0), &corners()), []);
        // With no finishing toolpath on the walls it is stock like any
        // other, measured where it is thickest.
        let unowned = findings(&stock, &|_| None, &[]);
        let faces: Vec<_> = unowned.iter().filter_map(|finding| finding.face).collect();
        assert!(!faces.is_empty(), "{unowned:?}");
        assert!(
            faces
                .iter()
                .all(|face| [WALL_AT_Y10, WALL_AT_X10].contains(face)),
            "{unowned:?}"
        );
        let thickest = unowned[0].observed.unwrap();
        assert!((thickest - 0.586).abs() < 0.1, "{unowned:?}");
    }

    /// A face smaller than the least stock the replay reports is not
    /// called finished: it is noted as not judged, unless stock was found
    /// on it anyway.
    #[test]
    fn a_face_too_small_to_judge_is_noted_as_unresolved() {
        let stock = milled(0.4);
        let context = Context {
            setup: Some("top"),
            ops: &[],
            tolerance: 0.05,
            mesh_deflection: 0.0,
            excess: false,
        };
        let left = findings(&stock, &wall_finish(0.0), &corners());
        // At a 0.25 mm spacing the least reported area is 1 mm².
        assert_eq!(least_area_mm2(stock.resolution_mm()), 1.0);
        let areas = [(WALL_AT_Y10, 0.5), (WALL_AT_X10, 60.0), (9, 0.5), (10, 1.0)];
        let unresolved = unresolved_faces(&stock, &context, areas, &left);
        let [note] = unresolved.as_slice() else {
            panic!("{unresolved:?}");
        };
        assert_eq!(note.code, code::FACE_UNRESOLVED);
        assert_eq!(note.class, Class::Inconclusive);
        assert_eq!(note.severity, Severity::Note);
        assert_eq!(note.face, Some(9));
        assert_eq!(note.area_mm2, Some(0.5));
    }

    /// A thread is read from the stock, not from what toolpaths there were:
    /// where the material between a hole's wall and its thread's major
    /// diameter still stands, the hole is not threaded; where a cutter took
    /// it, it is.
    #[test]
    fn a_thread_is_cut_where_the_stock_beyond_the_hole_wall_is_gone() {
        let stock = milled(0.0);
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
            depth: 4.0,
        };
        // One in the solid corner of the blank, one where the notch was
        // milled out, one whose face already reports stock.
        let holes = [hole(1, 5.0, 5.0), hole(2, 16.0, 16.0), hole(3, 5.0, 15.0)];
        let found = [Finding {
            face: Some(3),
            ..context.finding(code::STOCK_ON_FACE, Class::Excess, Severity::Warning)
        }];
        let left = threads_not_cut(&stock, &context, &holes, &found);
        let [thread] = left.as_slice() else {
            panic!("{left:?}");
        };
        assert_eq!(thread.code, code::THREAD_NOT_CUT);
        assert_eq!(thread.face, Some(1));
        assert_eq!(thread.severity, Severity::Note);
        assert_eq!(thread.text(), "M2×0.4 hole is not threaded");
        assert_eq!(crate::kind(thread), "left");
    }

    /// A finish that stops 0.4 mm short of one wall leaves that wall, and
    /// only it, with 0.4 mm of stock.
    #[test]
    fn a_skin_on_one_wall_is_one_finding_on_that_face() {
        let stock = milled(0.4);
        let left = findings(&stock, &wall_finish(0.0), &corners());
        let [skin] = left.as_slice() else {
            panic!("{left:?}");
        };
        assert_eq!(skin.code, code::STOCK_ON_FACE);
        // Shown, never held against the job: the stock may be meant.
        assert_eq!(skin.severity, Severity::Note);
        assert_eq!(skin.face, Some(WALL_AT_Y10));
        assert_eq!(skin.op.as_deref(), Some("walls"));
        assert!((skin.observed.unwrap() - 0.4).abs() < 1e-6, "{skin:?}");
        // The wall is 10 x 6 mm; the 2 mm by the corner is the cutter's.
        let area = skin.area_mm2.unwrap();
        assert!((40.0..=60.0).contains(&area), "{area}");
        // Each face has its own identity across replays.
        assert_ne!(
            skin.id(),
            Finding {
                face: Some(WALL_AT_X10),
                fingerprint: Some("face:5".into()),
                ..skin.clone()
            }
            .id()
        );
        // A finish that leaves 0.4 mm on purpose left nothing undone.
        assert_eq!(findings(&stock, &wall_finish(0.4), &corners()), []);
    }
}
