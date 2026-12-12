//! Where the work sits on a machine's table, and whether it fits there.
//!
//! A program's work frame is the controller's work offset. On a machine whose
//! profile models its table bodies, the collision check also needs the place
//! where that work offset sits on the table. Seat the work envelope (stock and
//! workholding) on the innermost table rotary's bodies: centred on them across
//! that rotary's axis, and resting against their face along it. A platter
//! turning about Z carries the work on its top. A chuck turning about X holds
//! it in front of its jaws, on the axis. A profile's `work_standoff_mm` leaves
//! that gap between the body and the work. Machines without table rotary
//! bodies seat the work on top of the bodies their innermost table slide
//! carries, such as a three-axis mill's worktable, so the work stands clear
//! of the saddle and bed below that table whatever its height. Machines with
//! neither keep the work frame as the body datum.

use chipwise_geom::{Aabb3, Point3, Vec3};
use chipwise_tools::RotarySide;

use crate::{BodyMount, MachineBody, MachineModel};

/// Overlap below this depth is resting contact, not interference.
const CONTACT_MM: f64 = 1e-3;

/// Placement of the work frame on the table bodies of one machine.
#[derive(Clone, Debug, PartialEq)]
pub struct TableSeat {
    /// Name of the body the work rests on.
    pub support: String,
    /// Translation from the work frame to the profile's body datum.
    pub table_from_work: [f64; 3],
}

/// A body that overlaps the seated work envelope at zero rotary angles.
#[derive(Clone, Debug, PartialEq)]
pub struct TableFitError {
    /// The seat the check used.
    pub seat: TableSeat,
    /// The overlapping body nearest the seat centre.
    pub body: String,
    /// Width in X and Y that the overlapping bodies leave clear around the seat
    /// centre, when the overlap lies to the sides of it.
    pub clear_width: [Option<f64>; 2],
}

/// The bodies the work rests on and their combined bounds, with the axis
/// it rests along: those carried by the table rotary closest to the work,
/// or without one, those carried by the innermost table slide (resting on
/// their top). `None` when the profile models neither.
fn support(model: &MachineModel) -> Option<(&str, Aabb3, usize)> {
    let (mount, along) = match model
        .rotaries()
        .iter()
        .find(|axis| axis.side == RotarySide::Table)
    {
        Some(inner) => {
            // The coordinate axis nearest the rotary's direction.
            let direction = inner.direction.get().abs().to_array();
            let along = (0..3)
                .max_by(|&a, &b| direction[a].total_cmp(&direction[b]))
                .expect("three axes");
            (BodyMount::Rotary(inner.name), along)
        }
        None => {
            let slide = model
                .linear()
                .iter()
                .map(|joint| joint.name)
                .filter(|name| model.table_linear()[name.index()])
                .max_by_key(|name| name.index())?;
            (BodyMount::Linear(slide), 2)
        }
    };
    let mut bodies = model.bodies().iter().filter(|body| body.mount == mount);
    let first = bodies.next()?;
    let bounds = bodies.fold(first.mesh.bounds(), |bounds, body| {
        union(bounds, body.mesh.bounds())
    });
    Some((&first.name, bounds, along))
}

/// Whether a body rides a head-side slide. Where it stands at zero joints
/// says nothing about where it is while the work is cut: the head moves it
/// away, and motion and travel are checked per move.
fn on_head_slide(model: &MachineModel, body: &MachineBody) -> bool {
    matches!(body.mount, BodyMount::Linear(joint) if !model.table_linear()[joint.index()])
}

fn union(a: Aabb3, b: Aabb3) -> Aabb3 {
    Aabb3 {
        min: a.min.min(b.min),
        max: a.max.max(b.max),
    }
}

/// Centre `work` (in work coordinates) on the innermost table rotary's bodies
/// across that rotary's axis, and rest it against their face along the axis,
/// on the side toward the body datum. `None` when the profile models no such
/// bodies.
pub fn seat_on_table(model: &MachineModel, work: Aabb3) -> Option<TableSeat> {
    let (name, platter, along) = support(model)?;
    let centre = (platter.min + platter.max) * 0.5;
    // A fourth-axis work zero already lies on the rotation line.
    // An asymmetric fixture must not push that line off the chuck centre.
    let mut offset = match model.axis_touch_off() {
        Some(pivot) => Vec3::from_array(pivot),
        None => centre - (work.min + work.max) * 0.5,
    };
    // The datum lies on the open side of a platter or chuck, never inside it.
    let standoff = model.work_standoff_mm();
    offset[along] = if centre[along] <= 0.0 {
        platter.max[along] + standoff - work.min[along]
    } else {
        platter.min[along] - standoff - work.max[along]
    };
    Some(TableSeat {
        support: name.to_owned(),
        table_from_work: offset.to_array(),
    })
}

/// Lift the lowest of `points` to `z`. Callers that choose their own table
/// height, such as the Lab cases, share this rule with [`seat_on_table`].
pub fn lift_to(points: impl IntoIterator<Item = Point3>, z: f64) -> f64 {
    z - points
        .into_iter()
        .map(|point| point.z)
        .fold(f64::INFINITY, f64::min)
}

/// Seat `work` and check it against every other body at zero rotary angles.
/// Motion is checked separately; this only asks whether the work can be
/// mounted at all.
pub fn check_table_fit(
    model: &MachineModel,
    work: Aabb3,
) -> Option<Result<TableSeat, TableFitError>> {
    let seat = seat_on_table(model, work)?;
    let shift = Vec3::from_array(seat.table_from_work);
    let placed = Aabb3 {
        min: work.min + shift,
        max: work.max + shift,
    };
    let (_, platter, _) = support(model)?;
    let centre = (platter.min + platter.max) * 0.5;
    let overlapping: Vec<_> = model
        .bodies()
        .iter()
        .filter(|body| body.name != seat.support && !on_head_slide(model, body))
        .filter(|body| {
            let bounds = body.mesh.bounds();
            (0..3).all(|i| {
                placed.max[i].min(bounds.max[i]) - placed.min[i].max(bounds.min[i]) > CONTACT_MM
            })
        })
        .collect();
    // Name the body that limits the seat: the one reaching nearest its centre.
    let reach = |bounds: Aabb3| {
        (0..2)
            .map(|i| {
                (bounds.min[i] - centre[i])
                    .max(centre[i] - bounds.max[i])
                    .max(0.0)
                    .powi(2)
            })
            .sum::<f64>()
    };
    let Some(first) = overlapping
        .iter()
        .min_by(|a, b| reach(a.mesh.bounds()).total_cmp(&reach(b.mesh.bounds())))
    else {
        return Some(Ok(seat));
    };
    // The clear width along an axis is the gap between the nearest overlapping
    // bodies on either side of the seat centre.
    let clear_width = std::array::from_fn(|i| {
        let low = overlapping
            .iter()
            .map(|body| body.mesh.bounds())
            .filter(|bounds| bounds.max[i] <= centre[i])
            .map(|bounds| bounds.max[i])
            .fold(f64::NEG_INFINITY, f64::max);
        let high = overlapping
            .iter()
            .map(|body| body.mesh.bounds())
            .filter(|bounds| bounds.min[i] >= centre[i])
            .map(|bounds| bounds.min[i])
            .fold(f64::INFINITY, f64::min);
        match (low.is_finite(), high.is_finite()) {
            (true, true) => Some(high - low),
            (true, false) => Some(2.0 * (centre[i] - low)),
            (false, true) => Some(2.0 * (high - centre[i])),
            (false, false) => None,
        }
    });
    Some(Err(TableFitError {
        seat,
        body: first.name.clone(),
        clear_width,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles;

    fn work(size: [f64; 3]) -> Aabb3 {
        // Work coordinates with the origin at the stock's top min corner.
        Aabb3 {
            min: Point3::new(0.0, 0.0, -size[2]),
            max: Point3::new(size[0], size[1], 0.0),
        }
    }

    // The generic three-axis mill has no rotary: the work stands centred on
    // its Y worktable, whose top is at Z-56, however tall it is. Its
    // spindle housing rides Z and does not limit the seat.
    #[test]
    fn work_on_a_three_axis_mill_rests_on_the_worktable() {
        let model = profiles::named("xyz").unwrap();
        let seat = check_table_fit(&model, work([44.0, 34.0, 120.0]))
            .unwrap()
            .unwrap();
        assert_eq!(seat.support, "Y worktable");
        assert_eq!(seat.table_from_work, [-22.0, -17.0, -56.0 + 120.0]);
    }

    #[test]
    fn small_work_rests_centred_on_the_platter() {
        let model = profiles::named("xyzac-table-table").unwrap();
        let seat = check_table_fit(&model, work([40.0, 30.0, 20.0]))
            .unwrap()
            .unwrap();
        assert_eq!(seat.support, "C platter");
        let [x, y, z] = seat.table_from_work;
        assert!(
            (x + 20.0).abs() < 1e-6 && (y + 15.0).abs() < 1e-6,
            "{x} {y}"
        );
        // The platter's top is 5 mm above its centre at Z-33.
        assert!((z - (-28.0 + 20.0)).abs() < 0.5, "{z}");
    }

    #[test]
    fn an_asymmetric_envelope_keeps_its_rotary_touch_off() {
        let mut model = profiles::named("xyza-table").unwrap();
        model.zero_on_a_axis();
        let seat = seat_on_table(&model, work([120., 80., 25.])).unwrap();
        assert_eq!(seat.table_from_work[1..], [0., 20.]);
        assert_eq!(model.rotaries()[0].pivot, [0.; 3]);
        assert_eq!(model.body_rotaries()[0].pivot, [0., 0., 20.]);
    }

    #[test]
    fn work_on_a_horizontal_rotary_sits_on_the_axis_in_front_of_the_chuck() {
        let model = profiles::named("xyza-table").unwrap();
        let seat = check_table_fit(&model, work([120.0, 80.0, 25.0]))
            .unwrap()
            .unwrap();
        assert_eq!(seat.support, "A chuck");
        let [x, y, z] = seat.table_from_work;
        // The jaws end at X-106 and the A axis runs through Y0 Z20.
        assert!((x + 106.0 - model.work_standoff_mm()).abs() < 1e-6, "{x}");
        assert!(model.work_standoff_mm() > 0.0);
        assert!(
            (y + 40.0).abs() < 1e-6 && (z - 32.5).abs() < 1e-6,
            "{y} {z}"
        );
        // Clear of the fixed bearing stand at every index.
        let stand = model
            .bodies()
            .iter()
            .find(|body| body.name == "A bearing stand")
            .unwrap()
            .mesh
            .bounds();
        assert!(stand.max.x < x);
    }

    #[test]
    fn wide_work_reports_the_cheek_gap() {
        let model = profiles::named("xyzac-table-table").unwrap();
        let error = check_table_fit(&model, work([150.0, 80.0, 30.0]))
            .unwrap()
            .unwrap_err();
        assert!(error.body.contains("cradle cheek"), "{error:?}");
        let gap = error.clear_width[0].unwrap();
        assert!((gap - 92.0).abs() < 1e-6, "{gap}");
    }

    // A head-head machine's table is fixed with the work: nothing moves
    // between them, so the work frame stays the body datum.
    #[test]
    fn machines_without_table_axes_keep_the_work_datum() {
        let model = profiles::named("xyzbc-head-head").unwrap();
        assert!(check_table_fit(&model, work([150.0, 80.0, 30.0])).is_none());
    }
}
