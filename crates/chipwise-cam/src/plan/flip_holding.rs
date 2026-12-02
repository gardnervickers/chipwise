//! Locate a reversed part on faces that the primary setup can machine.

use super::{
    FlipCandidate, Frame, LEVEL_EPS, Tri, V3, add, bounds, box_corners, cross, dot, r, rotate,
    scale, v3,
};
use crate::{Bounds, fixtures::JawAxis};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

const GRIP_MM: f64 = 6.0;
const MIN_CONTACT_MM: f64 = 3.0;
const CONTACT_LENGTH_MM: f64 = 12.0;
const SEAT_WIDTH_MM: f64 = 3.0;
const STOP_WIDTH_MM: f64 = 6.0;

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct FlipHolding {
    pub predecessor: String,
    pub operator_note: String,
    pub touch_off: FlipTouchOff,
    pub jaw_axis: JawAxis,
    pub grip_height_mm: f64,
    pub grip_available_mm: f64,
    pub jaw_opening_mm: f64,
    pub jaw_faces: [u64; 2],
    pub jaw_contact_bounds: Bounds,
    pub seat_face: u64,
    pub seat_bounds: [Bounds; 2],
    #[serde(default)]
    pub part_center: Option<V3>,
    pub stop_face: u64,
    pub stop_bounds: Bounds,
    pub profile_floor_z: Option<f64>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct FlipTouchOff {
    pub origin_model: V3,
    pub x: String,
    pub y: String,
    pub z: String,
    pub x_mm: f64,
    pub y_mm: f64,
    #[serde(default)]
    pub labels: Option<[String; 3]>,
}

impl FlipHolding {
    /// The support rectangles share their longitudinal span, so their
    /// convex hull is the rectangle between their outer limits.
    pub(crate) fn supports(&self, center: V3, margin: f64) -> bool {
        supports(self.seat_bounds, center, margin)
    }
}

#[derive(Debug, Serialize)]
pub(super) struct FlipHoldingRefusal {
    code: &'static str,
    setup: String,
    face_ids: Vec<usize>,
    grip_available_mm: Option<f64>,
    fixture: Option<&'static str>,
    detail: String,
    suggestion: &'static str,
}

impl FlipHoldingRefusal {
    fn new(candidate: &FlipCandidate, code: &'static str, detail: String) -> Self {
        let mut face_ids = BTreeSet::new();
        if let Some(profile) = &candidate.lower_profile {
            face_ids.extend(profile.face_ids.iter().copied());
        }
        if let Some(bottom) = &candidate.bottom {
            face_ids.extend(bottom.face_ids.iter().copied());
        }
        face_ids.extend(candidate.underside_faces.iter().copied());
        Self {
            code,
            setup: candidate.side.clone(),
            face_ids: face_ids.into_iter().collect(),
            grip_available_mm: None,
            fixture: None,
            detail,
            suggestion: "Use a soft-jaw nest or a screwed plate, or leave a thicker holding web for a dedicated fixture.",
        }
    }

    pub(super) fn unsupported_cut(candidate: &FlipCandidate, detail: String) -> Self {
        Self::new(candidate, "flip_cut_unresolved", detail)
    }

    pub(super) fn unsupported_fixture(candidate: &FlipCandidate) -> Self {
        Self::new(
            candidate,
            "flip_fixture_unsupported",
            "Automatic flip workholding requires the default vise model.".into(),
        )
    }
}

struct Plane<'a> {
    id: u64,
    axis: usize,
    direction: f64,
    offset: f64,
    triangles: &'a [Tri],
}

/// Workholding checked against the nominal primary cut and the opposite chart.
/// The downstream sweep verifies the cutters and holders against these boxes.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve(
    candidate: &FlipCandidate,
    primary_setup: &Value,
    primary: &Frame,
    opposite: &Frame,
    part: Bounds,
    mesh: &Value,
    triangles: &[Tri],
    faces: &HashMap<u64, &Value>,
    tolerance: f64,
    side_clearance_mm: f64,
) -> Result<FlipHolding, FlipHoldingRefusal> {
    let operations = primary_setup["operations"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let profile = operations.iter().find(|op| {
        op["kind"] == "outside_profile"
            || op["kind"] == "wall_finish" && op["needs_roughing"] == true
    });
    let Some(profile) = profile else {
        return Err(FlipHoldingRefusal::new(
            candidate,
            "flip_no_grip_faces",
            "No primary outside profile machines the grip and stop faces.".into(),
        ));
    };
    let from_primary_z = |z: f64| {
        // The opposite tool axis reverses primary Z, while the shifts
        // specify independent work origins in their respective frames.
        opposite.shift[2] + primary.shift[2] - z
    };
    let profile_floor = profile["floor_z"].as_f64().unwrap_or(primary.stock.1[2]);
    let cut_depth = candidate
        .lower_profile
        .as_ref()
        .map_or(profile_floor, |band| {
            band.primary_z_mm[1].max(profile_floor)
        });
    let primary_cut = from_primary_z(cut_depth);
    let profile_floor_z = candidate
        .lower_profile
        .as_ref()
        .map(|_| r(primary_cut - (3. * tolerance).max(0.5)));
    let (lo, hi) = bounds(&box_corners(part.min, part.max).map(|p| opposite.point(p)));
    let triangles = opposite.triangles(triangles);
    let opposite_ranges = mesh["faces"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let face_triangles = |id: u64| {
        let range = opposite_ranges.get(id as usize)?;
        let start = range[0].as_u64()? as usize;
        let count = range[1].as_u64()? as usize;
        triangles
            .get(start..start.checked_add(count)?)
            .filter(|ts| !ts.is_empty())
    };
    let underside_floor = candidate
        .underside_faces
        .iter()
        .filter_map(|&id| face_triangles(id as u64))
        .flatten()
        .flatten()
        .map(|p| p[2])
        .fold(hi[2], f64::min);
    let cut_floor = profile_floor_z.unwrap_or(hi[2]).min(underside_floor);
    let grip = GRIP_MM
        .min(primary_cut)
        .min(cut_floor - side_clearance_mm - tolerance)
        .max(0.);
    if grip < MIN_CONTACT_MM {
        let mut refusal = FlipHoldingRefusal::new(
            candidate,
            "flip_insufficient_grip",
            format!(
                "The primary cut and flip clearance leave {grip:.2} mm for a {MIN_CONTACT_MM:.0} mm minimum vise grip."
            ),
        );
        refusal.grip_available_mm = Some(r(grip));
        refusal.fixture = Some("Vise jaws");
        return Err(refusal);
    }
    let mut planes: Vec<_> = faces
        .iter()
        .filter_map(|(&id, face)| {
            if face["kind"] != "plane" {
                return None;
            }
            let normal = rotate(&opposite.rows, v3(&face["direction"]).ok()?);
            let axis = (0..3).find(|&i| normal[i].abs() > 1. - 1e-6)?;
            let triangles = face_triangles(id)?;
            let offset = triangles[0][0][axis];
            triangles
                .iter()
                .flatten()
                .all(|p| (p[axis] - offset).abs() <= LEVEL_EPS)
                .then_some(Plane {
                    id,
                    axis,
                    direction: normal[axis].signum(),
                    offset,
                    triangles,
                })
        })
        .collect();
    planes.sort_by_key(|plane| plane.id);
    let face_ids = |operation: &Value| {
        operation
            .get("faces")
            .or_else(|| operation.get("target_faces"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect::<BTreeSet<_>>()
    };
    let side_faces = face_ids(profile);
    let seat_faces: BTreeSet<_> = operations
        .iter()
        .filter(|op| matches!(op["kind"].as_str(), Some("facing" | "flat_finish")))
        .filter(|op| {
            op["floor_z"]
                .as_f64()
                .is_some_and(|z| (from_primary_z(z) - lo[2]).abs() <= tolerance.max(0.03))
        })
        .flat_map(face_ids)
        .collect();

    // Locate the uniform-density part on a machined plane. The predecessor
    // replay separately verifies the center of the workpiece as loaded.
    let part_center = volume_center(triangles).ok_or_else(|| {
        FlipHoldingRefusal::new(
            candidate,
            "flip_no_stable_seat",
            "The tessellation does not establish a solid center for seating.".into(),
        )
    })?;
    let stock_center =
        std::array::from_fn::<_, 3, _>(|i| opposite.stock.0[i].midpoint(opposite.stock.1[i]));
    let extents = Bounds { min: lo, max: hi };
    let mut available = 0.0_f64;
    let mut seat_available = false;
    for (along, jaw_axis) in [(0, JawAxis::X), (1, JawAxis::Y)] {
        let across = 1 - along;
        let opening = hi[across] - lo[across];
        if opening <= 2. * (SEAT_WIDTH_MM + LEVEL_EPS) {
            continue;
        }
        let side_faces = &side_faces;
        let side = |direction: f64| {
            let offset = if direction < 0. {
                lo[across]
            } else {
                hi[across]
            };
            planes.iter().filter(move |plane| {
                side_faces.contains(&plane.id)
                    && plane.axis == across
                    && plane.direction == direction
                    && (plane.offset - offset).abs() <= LEVEL_EPS
            })
        };
        for fraction in [0.5, 0.25, 0.75] {
            let center = lo[along] + fraction * (hi[along] - lo[along]);
            let length = [
                center - CONTACT_LENGTH_MM / 2.,
                center + CONTACT_LENGTH_MM / 2.,
            ];
            if length[0] < lo[along] || length[1] > hi[along] {
                continue;
            }
            let contact = |height| {
                let footprint = [length, [grip - height, grip]];
                Some([
                    side(-1.)
                        .find(|plane| covers(plane, [along, 2], footprint))?
                        .id,
                    side(1.)
                        .find(|plane| covers(plane, [along, 2], footprint))?
                        .id,
                ])
            };
            let actual_grip = contact_height(grip, |height| contact(height).is_some());
            available = available.max(actual_grip);
            let Some(jaw_faces) = contact(MIN_CONTACT_MM) else {
                continue;
            };
            let Some((seat_face, seat_bounds)) = [along, across].into_iter().find_map(|axis| {
                seat(
                    &planes,
                    &seat_faces,
                    extents,
                    part_center,
                    stock_center,
                    axis,
                    tolerance,
                )
            }) else {
                continue;
            };
            seat_available = true;
            let Some((stop_face, stop_bounds)) = stop(&planes, side_faces, extents, along, grip)
            else {
                continue;
            };
            let mut jaw_contact_bounds = extents;
            jaw_contact_bounds.min[along] = length[0];
            jaw_contact_bounds.max[along] = length[1];
            jaw_contact_bounds.min[2] = grip - MIN_CONTACT_MM;
            jaw_contact_bounds.max[2] = grip;
            let axis = ["X", "Y"];
            let flip_axis = (0..2)
                .find(|&i| primary.rows[i] == opposite.rows[i])
                .unwrap_or(0);
            let stop_datum = ("the part-facing side of the end stop", "end stop");
            let jaw_datum = ("the fixed jaw's contact plane", "fixed jaw");
            let ((x, x_label), (y, y_label)) = if along == 0 {
                (stop_datum, jaw_datum)
            } else {
                (jaw_datum, stop_datum)
            };
            let stop_at = if stop_bounds.max[along] > hi[along] + LEVEL_EPS {
                stop_bounds.min[along]
            } else {
                stop_bounds.max[along]
            };
            let (z, z_label) = ("the common top of the seating supports", "top of supports");
            let touch_off = FlipTouchOff {
                origin_model: opposite.origin_model,
                x: x.into(),
                y: y.into(),
                z: z.into(),
                labels: Some([x_label, y_label, z_label].map(str::to_owned)),
                x_mm: if along == 0 { stop_at } else { lo[across] },
                y_mm: if along == 1 { stop_at } else { lo[across] },
            };
            let [a, b] = seat_bounds.map(|rect| {
                format!(
                    "X{:.2}–{:.2} Y{:.2}–{:.2} mm",
                    rect.min[0], rect.max[0], rect.min[1], rect.max[1],
                )
            });
            let operator_note = format!(
                "Before loading, touch off X{:.2} at {x}, Y{:.2} at {y}, and Z0 at the support tops. Turn the blank 180° about the primary {} axis. Seat machined face {seat_face} on both supports at Z{:.2} mm in this work offset. Support 1 spans {a}. Support 2 spans {b}. Leave clearance under the rest of the face. Locate machined face {stop_face} against the end stop and close the jaws across {} on machined faces {} and {} (nominal gap {opening:.2} mm, jaw height {grip:.2} mm). Keep the retained web attached until the opposite program removes it.",
                touch_off.x_mm,
                touch_off.y_mm,
                axis[flip_axis],
                seat_bounds[0].max[2],
                axis[across],
                jaw_faces[0],
                jaw_faces[1],
            );
            return Ok(FlipHolding {
                predecessor: candidate.primary_setup.clone(),
                operator_note,
                touch_off,
                jaw_axis,
                grip_height_mm: r(grip),
                grip_available_mm: r(actual_grip),
                jaw_opening_mm: r(opening),
                jaw_faces,
                jaw_contact_bounds,
                seat_face,
                seat_bounds,
                part_center: Some(part_center),
                stop_face,
                stop_bounds,
                profile_floor_z,
            });
        }
    }
    let (code, detail) = if available + LEVEL_EPS < MIN_CONTACT_MM {
        (
            "flip_no_grip_faces",
            format!(
                "Machined parallel faces provide {available:.2} mm of continuous contact over a {CONTACT_LENGTH_MM:.0} mm jaw patch. At least {MIN_CONTACT_MM:.0} mm is required."
            ),
        )
    } else if seat_available {
        (
            "flip_no_stop",
            "The primary cut leaves no continuous machined face for the flip's end stop.".into(),
        )
    } else {
        (
            "flip_no_stable_seat",
            format!(
                "The finished walls provide {available:.2} mm of jaw contact, but no two support patches on the lowest machined plane enclose the finished part's center of gravity."
            ),
        )
    };
    let mut refusal = FlipHoldingRefusal::new(candidate, code, detail);
    refusal.grip_available_mm = Some(r(available));
    if code == "flip_no_stable_seat" {
        refusal.fixture = Some("Flip parallels");
        refusal.suggestion = "Use a soft-jaw nest with supports matched to the machined seating heights, or prepare a common seating plane in the primary setup.";
    }
    Err(refusal)
}

fn volume_center(triangles: &[Tri]) -> Option<V3> {
    let mut total = 0.;
    let mut moment = [0.; 3];
    for &[a, b, c] in triangles {
        let volume = dot(a, cross(b, c));
        total += volume;
        moment = add(moment, scale(add(add(a, b), c), volume));
    }
    (total.abs() > LEVEL_EPS).then(|| scale(moment, 1. / (4. * total)))
}

fn contact_height(grip: f64, fits: impl Fn(f64) -> bool) -> f64 {
    if fits(grip) {
        return grip;
    }
    let (mut low, mut high) = (0., grip);
    while high - low > 0.01 {
        let mid = low.midpoint(high);
        if fits(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    low
}

fn seat(
    planes: &[Plane<'_>],
    faces: &BTreeSet<u64>,
    part: Bounds,
    part_center: V3,
    stock_center: V3,
    along: usize,
    tolerance: f64,
) -> Option<(u64, [Bounds; 2])> {
    let across = 1 - along;
    let z = part.min[2];
    let candidates = || {
        planes.iter().filter(|plane| {
            faces.contains(&plane.id)
                && plane.axis == 2
                && plane.direction < 0.
                && (plane.offset - z).abs() <= LEVEL_EPS
        })
    };
    let patches = |plane: &Plane<'_>, span: [f64; 2], limits: [f64; 2], inset: f64| {
        let a = limits[0] + inset;
        let b = limits[1] - inset;
        if b - a <= 2. * SEAT_WIDTH_MM {
            return None;
        }
        let strips = [[a, a + SEAT_WIDTH_MM], [b - SEAT_WIDTH_MM, b]];
        let patches = strips
            .map(|strip| fixture_box([along, across, 2], [span, strip, [z - SEAT_WIDTH_MM, z]]));
        (supports(patches, part_center, tolerance)
            && strips
                .iter()
                .all(|&strip| covers(plane, [along, across], [span, strip])))
        .then_some((plane.id, patches))
    };

    // Prefer the usual edge supports when they also enclose the blank center.
    let span = [
        part_center[along].min(stock_center[along]) - CONTACT_LENGTH_MM,
        part_center[along].max(stock_center[along]) + CONTACT_LENGTH_MM,
    ];
    let limits = [part.min[across], part.max[across]];
    for inset in [2., 4., 6., 8.] {
        for plane in candidates() {
            if let Some((face, seat)) = patches(plane, span, limits, inset)
                && supports(seat, stock_center, tolerance)
            {
                return Some((face, seat));
            }
        }
    }

    // A step may leave only part of the planform at the seating height.
    // Derive inset support patches from the boundary of the machined land.
    let span = [
        part_center[along] - CONTACT_LENGTH_MM,
        part_center[along] + CONTACT_LENGTH_MM,
    ];
    candidates()
        .filter_map(|plane| {
            let limits = plane
                .triangles
                .iter()
                .flatten()
                .map(|p| p[across])
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], v| {
                    [lo.min(v), hi.max(v)]
                });
            let seat = [0.5, 1., 2., 4., 6., 8.]
                .into_iter()
                .find_map(|inset| patches(plane, span, limits, inset))?;
            let area = plane
                .triangles
                .iter()
                .map(|&[a, b, c]| {
                    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs()
                })
                .sum::<f64>();
            Some((area, seat))
        })
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, seat)| seat)
}

fn supports(patches: [Bounds; 2], center: V3, margin: f64) -> bool {
    (0..2).all(|axis| {
        let low = patches[0].min[axis].min(patches[1].min[axis]);
        let high = patches[0].max[axis].max(patches[1].max[axis]);
        center[axis] > low + margin && center[axis] < high - margin
    })
}

fn stop(
    planes: &[Plane<'_>],
    faces: &BTreeSet<u64>,
    part: Bounds,
    along: usize,
    grip: f64,
) -> Option<(u64, Bounds)> {
    let across = 1 - along;
    let height = [grip - MIN_CONTACT_MM, grip];
    for (at, direction, extent) in [
        (
            part.min[along],
            -1.,
            [part.min[along] - STOP_WIDTH_MM, part.min[along]],
        ),
        (
            part.max[along],
            1.,
            [part.max[along], part.max[along] + STOP_WIDTH_MM],
        ),
    ] {
        for fraction in [0.5, 0.25, 0.75] {
            let center = part.min[across] + fraction * (part.max[across] - part.min[across]);
            let span = [center - STOP_WIDTH_MM / 2., center + STOP_WIDTH_MM / 2.];
            if let Some(plane) = planes.iter().find(|plane| {
                faces.contains(&plane.id)
                    && plane.axis == along
                    && plane.direction == direction
                    && (plane.offset - at).abs() <= LEVEL_EPS
                    && covers(plane, [across, 2], [span, height])
            }) {
                return Some((
                    plane.id,
                    fixture_box([along, across, 2], [extent, span, height]),
                ));
            }
        }
    }
    None
}

fn fixture_box(axes: [usize; 3], intervals: [[f64; 2]; 3]) -> Bounds {
    let (mut min, mut max) = ([0.; 3], [0.; 3]);
    for (axis, [low, high]) in axes.into_iter().zip(intervals) {
        min[axis] = low;
        max[axis] = high;
    }
    Bounds { min, max }
}

/// Test actual tessellated contact, including holes and notches within a face.
fn covers(plane: &Plane<'_>, axes: [usize; 2], rectangle: [[f64; 2]; 2]) -> bool {
    let area = (rectangle[0][1] - rectangle[0][0]) * (rectangle[1][1] - rectangle[1][0]);
    let covered: f64 = plane
        .triangles
        .iter()
        .map(|triangle| {
            let mut polygon = triangle.map(|p| axes.map(|axis| p[axis])).to_vec();
            for (axis, [low, high]) in rectangle.into_iter().enumerate() {
                polygon = clip(&polygon, axis, low, 1.);
                polygon = clip(&polygon, axis, high, -1.);
            }
            polygon
                .iter()
                .zip(polygon.iter().cycle().skip(1))
                .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                .sum::<f64>()
                .abs()
                / 2.
        })
        .sum();
    covered >= area * (1. - 1e-6)
}

fn clip(polygon: &[[f64; 2]], axis: usize, edge: f64, side: f64) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    let signed_distance = |point: [f64; 2]| side * (point[axis] - edge);
    for (&a, &b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let (da, db) = (signed_distance(a), signed_distance(b));
        if (da >= 0.) != (db >= 0.) {
            let t = da / (da - db);
            out.push(std::array::from_fn(|i| a[i] + t * (b[i] - a[i])));
        }
        if db >= 0. {
            out.push(b);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machined_land_to_one_side_of_the_center_cannot_seat_the_part() {
        let triangles = [
            [[16., 0., 0.], [16., 40., 0.], [40., 0., 0.]],
            [[40., 0., 0.], [16., 40., 0.], [40., 40., 0.]],
        ];
        let planes = [Plane {
            id: 1,
            axis: 2,
            direction: -1.,
            offset: 0.,
            triangles: &triangles,
        }];
        let part = Bounds {
            min: [0.; 3],
            max: [40., 40., 30.],
        };
        let find_seat = |center| {
            seat(
                &planes,
                &BTreeSet::from([1]),
                part,
                center,
                [20., 20., 15.],
                1,
                0.1,
            )
        };
        assert!(find_seat([20., 20., 15.]).is_some());
        assert!(find_seat([15., 20., 15.]).is_none());
    }
}
