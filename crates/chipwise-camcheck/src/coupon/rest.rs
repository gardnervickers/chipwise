//! Open-ended channel for rest machining and pencil contact tests.

use std::f64::consts::FRAC_PI_2;

use chipwise_geom::{Point3, TriMesh};

use super::MeshBuilder;
use crate::Error;

/// A 10 mm long channel with a 6 mm nominal width, 3 mm high vertical walls
/// and a flat floor at Z = 0. Each interior corner has the requested radius.
pub fn channel(radius_mm: f64) -> Result<TriMesh, Error> {
    channel_of_length(radius_mm, 10.0)
}

/// [`channel`] cut to `length_mm` along X, centred on the origin.
pub fn channel_of_length(radius_mm: f64, length_mm: f64) -> Result<TriMesh, Error> {
    if !(length_mm > 0.0) {
        return Err(Error::Invalid(
            "The rest coupon length must be positive".into(),
        ));
    }
    if !(0.0..3.0).contains(&radius_mm) {
        return Err(Error::Invalid(
            "The rest coupon fillet must be in [0, 3) mm".into(),
        ));
    }
    let mut section = vec![(-5.0, 3.0, 1), (-3.0, 3.0, 2)];
    let r = radius_mm;
    if r > 0.0 {
        section.extend((0..=32).map(|i| {
            let a = FRAC_PI_2 * f64::from(i) / 32.0;
            (-3.0 + r * (1.0 - a.cos()), r * (1.0 - a.sin()), 3)
        }));
    } else {
        section.push((-3.0, 0.0, 3));
    }
    section.last_mut().unwrap().2 = 4;
    if r > 0.0 {
        section.extend((0..=32).map(|i| {
            let a = FRAC_PI_2 * f64::from(i) / 32.0;
            (3.0 - r * (1.0 - a.sin()), r * (1.0 - a.cos()), 5)
        }));
        section.last_mut().unwrap().2 = 6;
    } else {
        section.push((3.0, 0.0, 6));
    }
    section.extend([(3.0, 3.0, 7), (5.0, 3.0, 8)]);
    extrude_channel(&section, length_mm / 2.0)
}

/// A 10 mm long channel with the mold's 8° draft and 2 mm floor blends.
pub fn drafted_channel() -> Result<TriMesh, Error> {
    let draft = 8_f64.to_radians();
    let half_width = 5.0;
    let depth = 3.0;
    let radius = 2.0;
    let wall_top = half_width + depth * draft.tan();
    let centre = half_width - radius * (1.0 - draft.sin()) / draft.cos();
    let sweep = FRAC_PI_2 - draft;
    let mut section = vec![(-wall_top - 2.0, depth, 1), (-wall_top, depth, 2)];
    section.extend((0..=32).rev().map(|i| {
        let a = sweep * f64::from(i) / 32.0;
        (-centre - radius * a.sin(), radius * (1.0 - a.cos()), 3)
    }));
    if let Some(floor) = section.last_mut() {
        floor.2 = 4;
    }
    section.extend((0..=32).map(|i| {
        let a = sweep * f64::from(i) / 32.0;
        (centre + radius * a.sin(), radius * (1.0 - a.cos()), 5)
    }));
    if let Some(wall) = section.last_mut() {
        wall.2 = 6;
    }
    section.extend([(wall_top, depth, 7), (wall_top + 2.0, depth, 8)]);
    extrude_channel(&section, 5.0)
}

fn extrude_channel(section: &[(f64, f64, u32)], half: f64) -> Result<TriMesh, Error> {
    let at = |x, (y, z, _)| Point3::new(x, y, z);
    let bottom = |x, y| Point3::new(x, y, -1.0);
    let mut mesh = MeshBuilder::default();
    for pair in section.windows(2) {
        let a = pair[0];
        let b = pair[1];
        mesh.quad([at(-half, a), at(half, a), at(half, b), at(-half, b)], a.2);
        if a.0 < b.0 {
            mesh.quad(
                [
                    at(-half, b),
                    bottom(-half, b.0),
                    bottom(-half, a.0),
                    at(-half, a),
                ],
                9,
            );
            mesh.quad(
                [
                    at(half, a),
                    bottom(half, a.0),
                    bottom(half, b.0),
                    at(half, b),
                ],
                10,
            );
            mesh.quad(
                [
                    bottom(-half, a.0),
                    bottom(-half, b.0),
                    bottom(half, b.0),
                    bottom(half, a.0),
                ],
                11,
            );
        }
    }
    for (i, &top) in [(0, &section[0]), (1, &section[section.len() - 1])] {
        let mut wall = [
            at(-half, top),
            bottom(-half, top.0),
            bottom(half, top.0),
            at(half, top),
        ];
        if i == 1 {
            wall.reverse();
        }
        mesh.quad(wall, 12 + i);
    }
    mesh.build()
}

// Analytic reference programs used by the Lab and by the mutation oracle.
// The standalone harness only depends on library crates below the strategy
// layer. Strategy integration tests can replace these reference paths.
mod reference;
pub(super) use reference::{finishing, pencil, roughing};
