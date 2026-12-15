//! A sweep reports one witness per chord. Select the bodies in place and
//! the physical heights required by that chord before asking for a witness.

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

use chipwise_cam::engine::environment::ResolvedFixture;
use chipwise_contact::clearance::{ClearanceScene, ObstacleKind, SweepOptions};
use chipwise_cutter::Assembly;
use chipwise_geom::Unit3;
use chipwise_verify::clearance::{self, Chord, Contact};

use crate::frame::Frame;

/// The lowering key already covers the ordinary meshes. Equal relieved
/// meshes alone do not establish equal physical supports.
pub(super) fn check_inputs(fixtures: &[ResolvedFixture]) -> impl serde::Serialize + '_ {
    fixtures
        .iter()
        .map(|f| (&f.name, &f.operations, &f.support))
        .collect::<Vec<_>>()
}

/// Only an upright assembly has its lowest point at the tip. A straight
/// chord reaches its minimum at one endpoint. Allow for the whole decoded
/// deviation (controller blending and chording) when deciding if it can
/// cross a support. The sweep itself still enforces that same bound.
fn floor(chord: &Chord, frame: &Frame, up: Unit3) -> f64 {
    if chord.from.axis != up || chord.to.axis != up {
        return f64::NEG_INFINITY;
    }
    let z = |pose: chipwise_contact::ToolPose| frame.work(pose.tip.to_array())[2];
    z(chord.from).min(z(chord.to)) - chord.bound_mm
}

pub(super) fn sweep(
    fixtures: &[ResolvedFixture],
    assembly: &Assembly,
    chords: &[Chord],
    options: SweepOptions,
    frame: &Frame,
    ops: &[String],
    canceled: &AtomicBool,
) -> Result<Vec<Contact>, String> {
    let up = Unit3::new(chipwise_geom::Vec3::from_array(frame.rows[2]))
        .ok_or("Setup has no work Z axis")?;
    let supports = fixtures.iter().any(|f| f.support.is_some());
    // Bucket by actual scene rather than operation. Two operations can
    // share a scene, and a single operation can both touch and pass below
    // a seat. An unassigned move answers to every fixture in the setup.
    let mut groups: BTreeMap<Vec<(usize, bool)>, Vec<usize>> = BTreeMap::new();
    let mut key = Vec::with_capacity(fixtures.len());
    for (index, chord) in chords.iter().enumerate() {
        let op = chord.op.and_then(|i| ops.get(i));
        let reach = if supports && options.required_margin == 0. {
            floor(chord, frame, up)
        } else {
            f64::NEG_INFINITY
        };
        key.clear();
        for (id, fixture) in fixtures.iter().enumerate() {
            if op.is_none_or(|op| fixture.applies_to(op)) {
                let full = fixture.support.as_ref().is_some_and(|s| s.crossed(reach));
                key.push((id, full));
            }
        }
        if !key.is_empty() {
            if let Some(group) = groups.get_mut(&key) {
                group.push(index);
            } else {
                groups.insert(key.clone(), vec![index]);
            }
        }
    }

    let bands = assembly.bounding_cylinders();
    let mut contacts = Vec::new();
    for (key, indices) in groups {
        if canceled.load(Ordering::Relaxed) {
            return Err(super::SUPERSEDED.into());
        }
        let mut scene = ClearanceScene::new();
        let mut bounds = Vec::with_capacity(key.len());
        for (id, full) in key {
            let fixture = &fixtures[id];
            let mesh = if full {
                &fixture.support.as_ref().expect("crossed support").mesh
            } else {
                &fixture.mesh
            };
            scene
                .add_mesh(&fixture.name, ObstacleKind::Fixture, mesh, 0.)
                .map_err(|error| error.to_string())?;
            bounds.push(mesh.bounds());
        }
        let subset;
        let batch = if indices.len() == chords.len() {
            chords
        } else {
            subset = indices.iter().map(|&i| chords[i]).collect::<Vec<_>>();
            &subset
        };
        let found =
            clearance::sweep_scene(&scene, assembly, batch, options, Some((&bounds, &bands)))
                .map_err(|error| error.to_string())?;
        for mut contact in found {
            contact.chord = indices[contact.chord];
            contacts.push(contact);
        }
    }
    // Only consecutive contacts in the original motion form a single run.
    contacts.sort_unstable_by_key(|contact| contact.chord);
    Ok(contacts)
}

#[cfg(test)]
mod tests;
