//! A swept assembly against stock, answered from the stock model's own
//! exact test where the move allows it.
//!
//! [swept_stock_clear] bounds the sweep with boxes and asks whether each is
//! empty. Beside a stock surface the boxes cannot be proved empty, so a move
//! along a wall or over a floor it just cut comes back unproved. For a
//! straight move with a fixed tool axis, the stock can
//! test the tool's cylinders directly ([StockView::probe]), which is exact
//! on its rays.

use std::sync::OnceLock;

use chipwise_contact::{ContactBackend, PoseCurve, SweepOptions, SweepStatus};
use chipwise_cutter::{Assembly, Profile, SegmentRole};
use chipwise_geom::Curve3;
#[cfg(test)]
use chipwise_geom::{Unit3, Vec3};

use super::sweep::{SweptQuery, swept_boxes_clear, swept_stock_clear};
use crate::{Presence, Region, StockView};

/// How far stock may reach into the widened tool and be ignored: a
/// nanometre. It has to exceed the rounding of the test, so that a tool
/// resting exactly on a plane it cut is clear of that plane.
pub(super) const PROBE_TOLERANCE_MM: f64 = 1e-6;
/// Whether the swept assembly stays clear of stock, with the meaning of
/// [swept_stock_clear]: every band is widened by `margin` in all directions,
/// and with `cutting` only the non-cutting bands have to clear.
///
/// On a dexel view all three answers apply to the sampled representation.
/// [Presence::Clear] can miss material between rays. For approval of the
/// selected motion use [crate::motion::StockMotion].
/// [Presence::Material] is stock the model found inside a band's widened
/// cylinder; it is only reported for a band that is a cylinder, where the
/// test is the tool's own shape. [Presence::Unknown] proves nothing either
/// way, and a caller treats it as not clear.
///
/// A plane the stock was cut to is not stock. The test reads the rays
/// themselves and ignores stock reaching less than a nanometre into the
/// widened tool, so a tool travelling at a depth it has just cut is clear of
/// that floor, and is not held off by the sampling skin that
/// [StockView::section] shows there.
///
/// Moves the exact test does not cover (arcs, a changing axis, a band
/// thinner than the stock's ray spacing, a stock with no exact test) are
/// answered by [swept_stock_clear], as clear or unknown.
///
/// Set `CHIPWISE_STOCK_PROBE_CHECK=1` to compare every answer with the box
/// certificate and with the stock mesh, and print each disagreement to
/// standard error. It builds the stock mesh, so it is slow.
pub fn swept_stock_probe(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    assembly: &Assembly,
    cutting: bool,
    margin: f64,
) -> Presence {
    let answer = SweptQuery::probe(path, assembly.profile(), cutting, margin)
        .ask_same_snapshot(stock)
        .presence();
    if cross_check() {
        for disagreement in disagreements(stock, path, assembly, cutting, margin, answer) {
            let (from, to) = (path.pose(0.0).tip, path.pose(1.0).tip);
            eprintln!(
                "chipwise-stockview probe check: {disagreement}; move {from:?} to {to:?}, cutting {cutting}, margin {margin}, answer {answer:?}"
            );
        }
    }
    answer
}

/// [swept_stock_probe] read from `stock` itself.
pub(super) fn presence(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    tool: &Profile,
    cutting: bool,
    margin: f64,
) -> Presence {
    match exact_line(stock, path, tool, cutting, margin) {
        None | Some(Presence::Unknown) => {
            if swept_boxes_clear(stock, path, tool, cutting, margin) {
                Presence::Clear
            } else {
                Presence::Unknown
            }
        }
        Some(answer) => answer,
    }
}

/// The exact test, when the move is a straight line with a fixed axis. An
/// axis within rounding of a part axis is taken as that axis.
fn exact_line(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    tool: &Profile,
    cutting: bool,
    margin: f64,
) -> Option<Presence> {
    if !margin.is_finite() || margin < 0.0 {
        return Some(Presence::Unknown);
    }
    let (Curve3::Line { from, to }, axis) = path.fixed_curve()? else {
        return None;
    };
    let axis = crate::probe::sweep_axis(axis);
    let bands: Vec<_> = tool
        .bounding_cylinders()
        .into_iter()
        .filter(|band| !cutting || band.role != SegmentRole::Cutting)
        .collect();
    let mut answer = Presence::Clear;
    for band in &bands {
        if band.z_high <= band.z_low {
            // A flat face has no height to test. It is clear with any tested
            // band that contains it, such as the side it closes.
            let contained = bands.iter().any(|side| {
                side.z_high > side.z_low
                    && side.z_low <= band.z_low
                    && band.z_low <= side.z_high
                    && side.r_max >= band.r_max
            });
            if !contained {
                answer = Presence::Unknown;
            }
            continue;
        }
        let low = axis.get() * (band.z_low - margin);
        let region = Region::FlatCutterSweep {
            from: from + low,
            to: to + low,
            axis,
            radius: band.r_max + margin,
            flute: band.z_high - band.z_low + 2.0 * margin,
        };
        // A bounding cylinder is wider than a cone or a ball, so stock
        // inside it may still be clear of the tool: only the verdict counts.
        if !is_cylinder(tool, band.z_low, band.z_high) {
            if !stock.proves_clear(&region, PROBE_TOLERANCE_MM) {
                answer = Presence::Unknown;
            }
            continue;
        }
        match stock.probe(&region, PROBE_TOLERANCE_MM).presence {
            Presence::Clear => {}
            found @ Presence::Material { .. } => return Some(found),
            Presence::Unknown => answer = Presence::Unknown,
        }
    }
    Some(answer)
}

/// Whether the tool has one radius over the whole band.
fn is_cylinder(tool: &Profile, low: f64, high: f64) -> bool {
    let radius = |z| tool.radius_at(z);
    let ends = [radius(low), radius(low.midpoint(high)), radius(high)];
    high > low && ends[0].is_some() && ends.iter().all(|r| *r == ends[0])
}

fn cross_check() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("CHIPWISE_STOCK_PROBE_CHECK").is_some_and(|value| value == "1")
    })
}

/// Where an answer contradicts the box certificate or the stock mesh. An
/// answer of unknown contradicts nothing, and neither does a proof the other
/// checks could not reach. Mesh contact no deeper than the stock's sampling
/// error, or than an exact cylinder's circumscribed boundary reaches beyond
/// it, is not counted against a proof of clear.
fn disagreements(
    stock: &dyn StockView,
    path: &dyn PoseCurve,
    assembly: &Assembly,
    cutting: bool,
    margin: f64,
    answer: Presence,
) -> Vec<String> {
    let mut found = Vec::new();
    let boxes = swept_stock_clear(stock, path, assembly, cutting, margin);
    if boxes && matches!(answer, Presence::Material { .. }) {
        found.push("the boxes prove clear where the probe found stock".into());
    }
    let Ok(scenes) = stock.clearance_scenes(ContactBackend::default()) else {
        return found;
    };
    let scene = if cutting {
        &scenes.cuttable
    } else {
        &scenes.solid
    };
    let options = SweepOptions {
        required_margin: margin,
        ..SweepOptions::default()
    };
    let Ok(mesh) = chipwise_contact::swept_clearance_status(scene, assembly, path, options) else {
        return found;
    };
    let excess = scenes.source.prism.map_or(0.0, |prism| prism.excess());
    match (&mesh.status, answer) {
        // The mesh stands on the stock's cell lattice, up to the sampling
        // error off the rays. Contact shallower than that is the skin on a
        // plane the stock was cut to, not stock.
        (SweepStatus::Violation { s, .. }, Presence::Clear)
            if -mesh.min_sampled > stock.sampling_error() + excess =>
        {
            found.push(format!(
                "the probe proves clear where the mesh finds contact at s = {s}, {:.6} mm inside",
                -mesh.min_sampled
            ));
        }
        (SweepStatus::Clear, Presence::Material { .. }) => {
            found.push("the mesh proves clear where the probe found stock".into());
        }
        _ => {}
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CommitOptions, DexelStock, StockBlank, fixtures::*};
    use chipwise_contact::{LinearMove, ToolPose};
    use chipwise_geom::Point3;

    #[test]
    fn the_cross_check_reports_what_the_mesh_sees_differently() {
        let floor = 7.0486;
        let stock = DexelStock::new(
            StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 10.0))),
            settings(0.14),
        )
        .unwrap();
        let rows = raster(
            p(7.0, 7.0, floor),
            Vec3::new(6.0, 0.0, 0.0),
            Vec3::new(0.0, 6.0, 0.0),
            7,
        );
        let stock = stock
            .commit(
                &path("face", "flat", vec![lines(Unit3::Z, &rows)]),
                &table(&[("flat", flat(3.0, 8.0))]),
                CommitOptions::default(),
            )
            .unwrap();
        let tool = flat(1.0, 5.0);
        let check = |z: f64| {
            let pose = |x: f64| ToolPose {
                tip: p(x, 10.0, z),
                axis: Unit3::Z,
            };
            let motion = LinearMove::new(pose(7.0), pose(13.0), &tool).unwrap();
            let answer = swept_stock_probe(&stock, &motion, &tool, false, 0.0);
            (
                answer,
                disagreements(&stock, &motion, &tool, false, 0.0, answer),
            )
        };
        // Well clear and well inside, every check agrees.
        assert_eq!(check(9.0), (Presence::Clear, Vec::new()));
        let (inside, differences) = check(floor - 1.0);
        assert!(matches!(inside, Presence::Material { .. }));
        assert_eq!(differences, Vec::<String>::new());
        // Resting on the floor it cut, the probe is clear. The mesh carries
        // a skin there, 0.018 mm at this depth, within the sampling error.
        assert_eq!(check(floor), (Presence::Clear, Vec::new()));
    }

    /// Against an exact bar the cross-check agrees with answers known in
    /// closed form at every phase of the boundary's facets: a move 0.02 mm
    /// into the side holds stock, and one a quarter of the tessellation
    /// tolerance off it is clear, which its boundary may only touch within
    /// that tolerance.
    #[test]
    fn the_cross_check_agrees_with_an_analytic_bar_between_and_at_its_facets() {
        let (radius, tolerance) = (6.0, 0.05);
        let stock = crate::AnalyticStock::new(
            StockBlank::Cylinder {
                start: Point3::ZERO,
                end: p(20.0, 0.0, 0.0),
                radius,
            },
            tolerance,
        )
        .unwrap();
        let tool = flat(0.5, 1.0);
        // Twenty-four turns of 15 degrees about X, off any corner of the
        // 25-sided boundary.
        let (cos, sin) = (0.965_925_826_289_068_3, 0.258_819_045_102_520_7);
        let mut across = Vec3::new(0.0, 1.0, 0.013).normalize();
        for _ in 0..24 {
            across = Vec3::new(
                0.0,
                cos * across.y - sin * across.z,
                sin * across.y + cos * across.z,
            );
            for (gap, answer) in [
                (
                    -0.02,
                    Presence::Material {
                        witness: across * radius,
                        depth_mm: 0.02,
                        fraction: None,
                    },
                ),
                (tolerance / 4.0, Presence::Clear),
            ] {
                let pose = |x: f64| ToolPose {
                    tip: p(x, 0.0, 0.0) + across * (radius + 0.5 + gap),
                    axis: Unit3::X,
                };
                let motion = LinearMove::new(pose(2.0), pose(15.0), &tool).unwrap();
                assert_eq!(
                    disagreements(&stock, &motion, &tool, false, 0.0, answer),
                    Vec::<String>::new(),
                    "gap {gap} at {across}"
                );
            }
        }
    }
}
