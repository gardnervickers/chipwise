//! Clearance of decoded motion from what the stock sweep does not model:
//! fixtures and the machine's own bodies.
//!
//! The stock sweep sees stock and the part. A program can still drive the
//! holder into a clamp or the spindle head into a trunnion. These checks run
//! on the same decoded motion, in the frame the bodies are modelled in, and
//! are shared by the product replay and the gate's harness.
//!
//! - [chords] cuts decoded joint moves into straight pieces with a bound on
//!   how far the real tool may stray from each.
//! - [sweep_scene] certifies one tool assembly along its chords against a
//!   scene, and returns each contact or uncertified piece.
//! - [machine_collision] checks the machine's bodies along one decoded move.
//! - [sweep_part] certifies one cutter along its chords against the finished
//!   part and returns each gouge deeper than the tolerance. Its answer does
//!   not depend on the stock grid's ray spacing, so it finds a gouge too
//!   narrow for the rays to cross.
//! - [PartScene] does the same and, with a [GougeMemo], does not sweep
//!   again a chord it has already answered for that part and that tool.
//! - [fixture_findings], [machine_finding] and [gouge_findings] turn those
//!   into [Finding]s.

use chipwise_contact::{
    ContactError, ToolPose,
    clearance::{
        BodyAssembly, ClearanceScene, GougeReport, LinearMove, PoseCurve, SceneObstacle,
        SweepOptions, SweepStatus, swept_clearance_batch, swept_gouge_batch,
    },
};
use chipwise_cutter::{Assembly, BoundingCylinder, ComponentKind};
use chipwise_finding::{At, Body, Class, Code, Finding, Frame, Severity, Span, ToolPart};
use chipwise_geom::{Aabb3, Point3, TriMesh, Unit3, Vec3, removal::RemovalVolumes};
use chipwise_kinematics::{Kinematics, MachineBodyChecker, MachineCollision, Pose};
use chipwise_sim::motion::{Interpolation, JointMove, MoveKind, MoveSource};
use chipwise_trig::hypot;
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use crate::Context;

/// The tool assembly meets a fixture.
pub const FIXTURE_CONTACT: Code = Code::new("replay.fixture_contact");
/// Clearance from the fixtures could not be certified along a move.
pub const FIXTURE_CLEARANCE_UNRESOLVED: Code = Code::new("replay.fixture_clearance_unresolved");
/// A machine body meets another body, a fixture, the part or the stock.
pub const MACHINE_COLLISION: Code = Code::new("replay.machine_collision");
/// Clearance of the machine's bodies could not be certified along a move.
pub const MACHINE_CLEARANCE_UNRESOLVED: Code = Code::new("replay.machine_clearance_unresolved");

/// The cutter's path could not be certified clear of the part along a move.
pub const GOUGE_UNRESOLVED: Code = Code::new("replay.gouge_unresolved");

/// Chord error allowed when a curved or turning move is cut into chords, in
/// millimetres. It is added to each such chord's bound.
pub const CHORD_TOLERANCE_MM: f64 = 0.005;

/// One straight piece of decoded motion, in the frame of the bodies it is
/// checked against.
#[derive(Clone, Copy, Debug)]
pub struct Chord {
    /// Pose at the start.
    pub from: ToolPose,
    /// Pose at the end.
    pub to: ToolPose,
    /// How far the real tool may stray from this chord, in millimetres:
    /// controller blending plus the chording of curves.
    pub bound_mm: f64,
    /// Time at the start, in seconds.
    pub t0: f64,
    /// Time at the end, in seconds.
    pub t1: f64,
    /// The caller's line for this piece: a program line, or an index into
    /// its own provenance table.
    pub line: usize,
    /// Operation index of the move this piece belongs to.
    pub op: Option<usize>,
    /// Place of that move in the operation's canonical motion.
    pub source: Option<MoveSource>,
}

/// Where a tool assembly meets a scene, or where clearance stays uncertified.
#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    /// Index of the chord in the slice that was swept.
    pub chord: usize,
    /// Parameter of the witness along the chord, from 0 to 1.
    pub s: f64,
    /// Witness on the obstacle, or the tip at the middle of an uncertified
    /// interval.
    pub point: Point3,
    /// The obstacle and the tool component that meet. `None` when clearance
    /// could not be certified and no obstacle was identified.
    pub witness: Option<(String, ComponentKind)>,
}

impl Contact {
    /// Time of the witness on its chord, in seconds.
    pub fn time(&self, chord: &Chord) -> f64 {
        chord.t0 + self.s * (chord.t1 - chord.t0)
    }
}

/// Cut one tool's decoded joint moves into chords.
///
/// `machine` is the kinematics the moves were decoded with. `to_scene`
/// carries a pose from that replay's frame into the frame of the bodies. A
/// straight move with a fixed tool axis is one chord; any other move is
/// sampled no further apart than `spacing_mm`.
pub fn chords(
    machine: &dyn Kinematics,
    moves: &[JointMove],
    tool: usize,
    spacing_mm: f64,
    to_scene: &dyn Fn(Pose) -> Pose,
) -> Result<Vec<Chord>, String> {
    let scene_pose = |pose: Pose| -> Result<ToolPose, String> {
        let pose = to_scene(pose);
        Ok(ToolPose {
            tip: Point3::from_array(pose.tip),
            axis: Unit3::new(Vec3::from_array(pose.axis))
                .ok_or("A decoded move has no tool axis")?,
        })
    };
    let mut chords = Vec::new();
    for movement in moves.iter().filter(|movement| movement.tool == Some(tool)) {
        let straight = movement.is_constant_axis_linear();
        let samples = if straight {
            vec![
                (0.0, movement.t0, movement.pose(machine, 0.0)),
                (1.0, movement.t1, movement.pose(machine, 1.0)),
            ]
        } else {
            movement
                .samples_with_chord_tolerance(machine, spacing_mm, CHORD_TOLERANCE_MM)
                .map_err(|error| format!("Line {}: {error}", movement.line))?
                .into_iter()
                .map(|sample| (sample.f, sample.time, sample.pose))
                .collect()
        };
        let chording = if straight { 0.0 } else { CHORD_TOLERANCE_MM };
        for pair in samples.windows(2) {
            let [(f0, t0, from), (f1, t1, to)] = [pair[0], pair[1]];
            let curve = match movement.kind {
                MoveKind::Spline(curve) => curve.chord_error_bound() * (f1 - f0).powi(2),
                _ => 0.0,
            };
            chords.push(Chord {
                from: scene_pose(from)?,
                to: scene_pose(to)?,
                bound_mm: movement.blend_mm + chording + curve,
                t0,
                t1,
                line: movement.line,
                op: movement.op,
                source: movement.source,
            });
        }
    }
    Ok(chords)
}

#[derive(Default)]
struct Batch {
    chords: Vec<usize>,
    curves: Vec<LinearMove>,
    bound_mm: f64,
}

/// Certify one tool assembly along its chords against a scene.
///
/// Returns a [Contact] for each chord that violates the scene's clearance
/// or whose clearance could not be certified, in chord order.
///
/// `separation` is an optional quick rejection: the obstacles' bounds and
/// the assembly bands to hold clear of them. A chord whose swept bands stay
/// outside every bound is clear without a sweep.
pub fn sweep_scene(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    chords: &[Chord],
    options: SweepOptions,
    separation: Option<(&[Aabb3], &[BoundingCylinder])>,
) -> Result<Vec<Contact>, ContactError> {
    let mut batches = [Batch::default(), Batch::default()];
    for (index, chord) in chords.iter().enumerate() {
        let curve = LinearMove::new(chord.from, chord.to, assembly)?;
        if separation.is_some_and(|(bounds, bands)| {
            swept_bounds_clear(
                &curve,
                bounds,
                bands,
                options.tolerance + options.required_margin + chord.bound_mm,
            )
        }) {
            continue;
        }
        let batch = &mut batches[usize::from(chord.bound_mm > 0.0)];
        batch.bound_mm = batch.bound_mm.max(chord.bound_mm);
        batch.curves.push(curve);
        batch.chords.push(index);
    }
    let mut found = Vec::new();
    for batch in batches.into_iter().filter(|batch| !batch.chords.is_empty()) {
        // A fixed tool axis makes the chord error a translation bound for
        // every point on the assembly. Reserve it in the clearance margin.
        let options = SweepOptions {
            required_margin: options.required_margin + batch.bound_mm,
            ..options
        };
        let results = swept_clearance_batch(scene, assembly, &batch.curves, options);
        for ((chord, curve), report) in batch.chords.into_iter().zip(batch.curves).zip(results) {
            let unresolved = |s: f64| (s, curve.pose(s).tip, None);
            let (s, point, witness) = match report?.status {
                SweepStatus::Clear => continue,
                SweepStatus::Violation { s, report } => match report.worst {
                    Some(witness) => (
                        s,
                        witness.witness_part_point,
                        Some((witness.obstacle_name, witness.tool_component)),
                    ),
                    None => unresolved(s),
                },
                SweepStatus::Unknown { s_range: [a, b] } => unresolved(a.midpoint(b)),
            };
            found.push(Contact {
                chord,
                s,
                point,
                witness,
            });
        }
    }
    found.sort_by_key(|contact| contact.chord);
    Ok(found)
}

/// Where a cutter gouges the part along a chord, or where the sweep could
/// not certify that it does not.
#[derive(Clone, Debug, PartialEq)]
pub struct Gouge {
    /// Index of the chord in the slice that was swept.
    pub chord: usize,
    /// Parameter of the witness along the chord, from 0 to 1.
    pub s: f64,
    /// Witness on the part, or the tip at the middle of an uncertified
    /// interval.
    pub point: Point3,
    /// Depth inside the part in millimetres. `None` when the sweep could
    /// not certify the chord and found no gouge either.
    pub depth: Option<f64>,
}

impl Gouge {
    /// Time of the witness on its chord, in seconds.
    pub fn time(&self, chord: &Chord) -> f64 {
        chord.t0 + self.s * (chord.t1 - chord.t0)
    }
}

/// Certify one cutter along its chords against the finished part.
///
/// `scene` holds the part, with any authorized removal. A chord gouges when
/// the cutting surfaces go deeper into the part than `tolerance_mm` plus the
/// chord's own bound: a path known only to within its bound cannot show a
/// gouge smaller than that. Returns each gouging or uncertified chord, in
/// chord order.
pub fn sweep_part(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    chords: &[Chord],
    tolerance_mm: f64,
) -> Result<Vec<Gouge>, ContactError> {
    sweep_gouges(scene, assembly, chords, tolerance_mm, None)
}

/// The finished part as the gouge sweep sees it, and nothing else: no
/// clearance, no allowance, no authorized removal. Because it is made from
/// the mesh alone, it can say which part it is, and a [GougeMemo] can
/// remember what the sweep answered for it.
pub struct PartScene<'a> {
    scene: ClearanceScene<'a>,
    identity: Digest,
}

impl<'a> PartScene<'a> {
    /// `part` in the frame the chords are given in.
    pub fn new(part: &'a TriMesh) -> Result<Self, ContactError> {
        let mut scene = ClearanceScene::new();
        scene.add_part("finished part", part, 0.0, 0.0)?;
        let mut hash = Sha256::new();
        hash.update((part.vertices().len() as u64).to_le_bytes());
        for vertex in part.vertices() {
            for value in [vertex.x, vertex.y, vertex.z] {
                hash.update(value.to_bits().to_le_bytes());
            }
        }
        for triangle in part.triangles() {
            for index in triangle {
                hash.update(index.to_le_bytes());
            }
        }
        Ok(Self {
            scene,
            identity: digest(hash),
        })
    }

    /// As [sweep_part]. A chord `memo` already holds the answer for, with
    /// this part, this assembly and the allowance the chord is swept at, is
    /// not swept again.
    pub fn sweep(
        &self,
        assembly: &Assembly,
        chords: &[Chord],
        tolerance_mm: f64,
        memo: Option<&GougeMemo>,
    ) -> Result<Vec<Gouge>, ContactError> {
        let memo = memo.map(|memo| (memo, self.identity));
        sweep_gouges(&self.scene, assembly, chords, tolerance_mm, memo)
    }
}

/// Apply each operation's authorized cuts to the bare part sweep. Only a
/// confirmed gouge has a witness to test against a removal volume. The tip
/// at the midpoint of an uncertain interval says nothing about clearance
/// along the rest of the chord. Retry those chords with the removal in the
/// scene, keeping that cost off the ordinary sweep (#198).
pub fn apply_authorized_removal(
    part: &TriMesh,
    assembly: &Assembly,
    chords: &[Chord],
    mut gouges: Vec<Gouge>,
    authorized: &BTreeMap<String, RemovalVolumes>,
    context: &Context<'_>,
) -> Result<Vec<Gouge>, ContactError> {
    let mut doubtful = BTreeMap::new();
    gouges.retain(|gouge| {
        let Some(op) = chords[gouge.chord].op else {
            return true;
        };
        let Some(volumes) = context.ops.get(op).and_then(|id| authorized.get(id)) else {
            return true;
        };
        if gouge.depth.is_some() {
            return volumes.deviation_distance(gouge.point) > context.tolerance;
        }
        let (_, pending) = doubtful.entry(op).or_insert_with(|| (volumes, Vec::new()));
        pending.push(gouge.chord);
        false
    });
    if doubtful.is_empty() {
        return Ok(gouges);
    }
    for (volumes, pending) in doubtful.into_values() {
        gouges.extend(sweep_with_removal(
            part,
            volumes,
            assembly,
            chords,
            &pending,
            context.tolerance,
        )?);
    }
    gouges.sort_by_key(|gouge| gouge.chord);
    Ok(gouges)
}

/// Sweep again the chords at `doubtful`, which the sweep against the bare
/// part could not certify, with an operation's authorized `removal` in the
/// scene: material the operation is meant to cut away is not part to stay
/// clear of. A chamfer cuts its bevel into the finished edge, so its cone
/// runs along the part where the bare sweep cannot settle. Returns what is
/// left, numbered as in `chords`: gouges outside the removal and chords
/// still uncertified. Only an operation's own chords may be given.
pub fn sweep_with_removal(
    part: &TriMesh,
    removal: &RemovalVolumes,
    assembly: &Assembly,
    chords: &[Chord],
    doubtful: &[usize],
    tolerance_mm: f64,
) -> Result<Vec<Gouge>, ContactError> {
    if doubtful.is_empty() {
        return Ok(Vec::new());
    }
    let mut scene = ClearanceScene::new();
    scene.add_part("finished part", part, 0.0, 0.0)?;
    scene.set_authorized_removal(removal.clone());
    scene.prepare_removal_clearance(assembly, tolerance_mm);
    let subset: Vec<Chord> = doubtful.iter().map(|&index| chords[index]).collect();
    let mut found = sweep_gouges(&scene, assembly, &subset, tolerance_mm, None)?;
    for gouge in &mut found {
        gouge.chord = doubtful[gouge.chord];
    }
    Ok(found)
}

type Digest = [u8; 16];

fn digest(hash: Sha256) -> Digest {
    let mut out = Digest::default();
    out.copy_from_slice(&hash.finalize()[..16]);
    out
}

/// What the sweep found on one chord: nothing, or a witness with its
/// parameter, point and depth as in [Gouge].
type Answer = Option<(f64, [f64; 3], Option<f64>)>;

/// Answers of the gouge sweep, kept by what was asked.
///
/// The sweep of one chord depends only on the part, the tool assembly, the
/// chord's two poses and the allowance it is swept at. The memo's key is a
/// hash of exactly those, so an answer taken from it is the answer the
/// sweep would give. It holds no reference to a job or a plan and can be
/// shared by every replay in a process. A sweep that fails is not kept.
#[derive(Default)]
pub struct GougeMemo {
    answers: Mutex<HashMap<Digest, Answer>>,
    reused: AtomicUsize,
    swept: AtomicUsize,
}

impl GougeMemo {
    /// Past this many answers the memo starts again from empty.
    const LIMIT: usize = 1 << 20;

    /// Chords answered from the memo, and chords swept, since it was made.
    pub fn counts(&self) -> (usize, usize) {
        (
            self.reused.load(Ordering::Relaxed),
            self.swept.load(Ordering::Relaxed),
        )
    }
}

fn sweep_gouges(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    chords: &[Chord],
    tolerance_mm: f64,
    memo: Option<(&GougeMemo, Digest)>,
) -> Result<Vec<Gouge>, ContactError> {
    // The sweep allows a penetration of its tolerance, so chords are grouped
    // by the allowance each needs: the tolerance alone for a straight
    // commanded move, the tolerance plus the bound for a blended or chorded
    // one.
    let mut batches = [Batch::default(), Batch::default()];
    for (index, chord) in chords.iter().enumerate() {
        let batch = &mut batches[usize::from(chord.bound_mm > 0.0)];
        batch.bound_mm = batch.bound_mm.max(chord.bound_mm);
        batch.chords.push(index);
    }
    // Everything but the chord that an answer depends on. An assembly that
    // cannot be written down has no identity, and is swept without the memo.
    let asked = memo.and_then(|(memo, part)| {
        let assembly = serde_json::to_vec(assembly).ok()?;
        let mut hash = Sha256::new();
        hash.update(part);
        hash.update((assembly.len() as u64).to_le_bytes());
        hash.update(&assembly);
        Some((memo, hash))
    });
    let mut found = Vec::new();
    let mut gouge = |chord: usize, answer: Answer| {
        if let Some((s, [x, y, z], depth)) = answer {
            found.push(Gouge {
                chord,
                s,
                point: Point3::new(x, y, z),
                depth,
            });
        }
    };
    for batch in batches.into_iter().filter(|batch| !batch.chords.is_empty()) {
        let options = SweepOptions {
            tolerance: tolerance_mm + batch.bound_mm,
            ..SweepOptions::default()
        };
        let keys: Option<Vec<Digest>> = asked.as_ref().map(|(_, asked)| {
            batch
                .chords
                .iter()
                .map(|&index| {
                    let chord = &chords[index];
                    let mut hash = asked.clone();
                    hash.update(options.tolerance.to_bits().to_le_bytes());
                    for pose in [chord.from, chord.to] {
                        let axis = pose.axis.get();
                        for value in [pose.tip.x, pose.tip.y, pose.tip.z, axis.x, axis.y, axis.z] {
                            hash.update(value.to_bits().to_le_bytes());
                        }
                    }
                    digest(hash)
                })
                .collect()
        });
        // Take what is already known, and sweep the rest.
        let mut pending = Vec::new();
        match asked.as_ref().zip(keys.as_ref()) {
            Some(((memo, _), keys)) => {
                let answers = memo.answers.lock().expect("gouge memo");
                for (&chord, key) in batch.chords.iter().zip(keys) {
                    match answers.get(key) {
                        Some(answer) => gouge(chord, *answer),
                        None => pending.push((chord, Some(*key))),
                    }
                }
                memo.reused
                    .fetch_add(batch.chords.len() - pending.len(), Ordering::Relaxed);
                memo.swept.fetch_add(pending.len(), Ordering::Relaxed);
            }
            None => pending.extend(batch.chords.iter().map(|&chord| (chord, None))),
        }
        let curves = pending
            .iter()
            .map(|&(chord, _)| {
                LinearMove::for_gouge(chords[chord].from, chords[chord].to, assembly)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let results = swept_gouge_batch(scene, assembly, &curves, options);
        let mut learned = Vec::new();
        for (((chord, key), curve), report) in pending.into_iter().zip(curves).zip(results) {
            let answer = match report?.status {
                SweepStatus::Unknown { .. } => {
                    refine(scene, assembly, &curve, options, REFINE_LEVELS)?
                }
                status => answer(status, &curve),
            };
            gouge(chord, answer);
            learned.extend(key.map(|key| (key, answer)));
        }
        if let Some((memo, _)) = asked.as_ref() {
            let mut answers = memo.answers.lock().expect("gouge memo");
            if answers.len() + learned.len() > GougeMemo::LIMIT {
                answers.clear();
            }
            answers.extend(learned);
        }
    }
    found.sort_by_key(|gouge| gouge.chord);
    Ok(found)
}

/// A sweep's answer for one move, with the move's own parameter.
fn answer(status: SweepStatus<GougeReport>, curve: &LinearMove) -> Answer {
    match status {
        SweepStatus::Clear => None,
        SweepStatus::Violation { s, report } => {
            let point = report
                .witness_part_point
                .unwrap_or_else(|| curve.pose(s).tip);
            Some((s, point.to_array(), Some(report.depth)))
        }
        SweepStatus::Unknown { s_range: [a, b] } => {
            let s = a.midpoint(b);
            Some((s, curve.pose(s).tip.to_array(), None))
        }
    }
}

/// Pieces an uncertified move is swept again in, and how many times a piece
/// still uncertified is cut again.
const REFINE_PIECES: usize = 8;
const REFINE_LEVELS: u8 = 2;

/// Sweep a move the sweep could not certify again, in pieces. The pieces
/// are the same motion (the tip runs linearly and the axis along the same
/// great circle, at the same rate), so together they answer for the move
/// at the same tolerance; each piece only gets the sweep's whole budget of
/// evaluations to itself. A gouge in any piece is the move's gouge; a piece
/// still uncertified after the last level leaves the move uncertified.
/// A chamfer mill running along a hole's rim was left in doubt this way
/// though it clears the part (ux40 r2 S8).
fn refine(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    curve: &LinearMove,
    options: SweepOptions,
    levels: u8,
) -> Result<Answer, ContactError> {
    let n = REFINE_PIECES as f64;
    let pieces = (0..REFINE_PIECES)
        .map(|k| {
            LinearMove::for_gouge(
                curve.pose(k as f64 / n),
                curve.pose((k + 1) as f64 / n),
                assembly,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let reports = swept_gouge_batch(scene, assembly, &pieces, options);
    let mut doubt = None;
    for (k, (piece, report)) in pieces.iter().zip(reports).enumerate() {
        let found = match report?.status {
            SweepStatus::Unknown { .. } if levels > 0 => {
                refine(scene, assembly, piece, options, levels - 1)?
            }
            status => answer(status, piece),
        };
        match found {
            None => {}
            Some((s, point, Some(depth))) => {
                return Ok(Some(((k as f64 + s) / n, point, Some(depth))));
            }
            Some((s, point, None)) => {
                doubt.get_or_insert(((k as f64 + s) / n, point, None));
            }
        }
    }
    Ok(doubt)
}

/// Whether the bands swept along a chord stay outside every obstacle bound.
fn swept_bounds_clear(
    curve: &LinearMove,
    obstacles: &[Aabb3],
    bands: &[BoundingCylinder],
    margin: f64,
) -> bool {
    let start = curve.pose(0.0);
    let end = curve.pose(1.0);
    let tips = Aabb3::from_points([start.tip, end.tip]);
    let axis = curve.pose(0.5).axis.get().normalize();
    let half_angle = start.axis.angle_to(&end.axis) * 0.5;
    let radial = Vec3::new(
        hypot(axis.y, axis.z),
        hypot(axis.x, axis.z),
        hypot(axis.x, axis.y),
    );
    bands.iter().all(|band| {
        let low = axis * band.z_low;
        let high = axis * band.z_high;
        let radial = radial * band.r_max;
        let radius = hypot(band.z_low.abs().max(band.z_high.abs()), band.r_max);
        // Tip translation is enclosed componentwise. From the midpoint,
        // angular travel displaces every band point by at most radius * angle.
        let roundoff = 128.0
            * f64::EPSILON
            * (tips.min.abs().max(tips.max.abs()).max_element() + radius + 1.0);
        let bounds = Aabb3 {
            min: tips.min + low.min(high) - radial,
            max: tips.max + low.max(high) + radial,
        }
        .expanded(margin + radius * half_angle + roundoff);
        !bounds.is_empty()
            && obstacles
                .iter()
                .all(|obstacle| !bounds.intersects(obstacle))
    })
}

/// Check the machine's bodies along one decoded move.
///
/// `machine` is the kinematics the move was decoded with and `to_scene`
/// carries a tip from that replay's frame into the part frame the checker
/// and the obstacles are in. `assembly` is the tool the move carries.
pub fn machine_collision(
    checker: &MachineBodyChecker<'_>,
    obstacles: &[SceneObstacle<'_>],
    assembly: Option<&BodyAssembly>,
    machine: &dyn Kinematics,
    movement: &JointMove,
    to_scene: &dyn Fn([f64; 3]) -> [f64; 3],
) -> Option<MachineCollision> {
    let tip_at = |fraction| Vec3::from_array(to_scene(movement.pose(machine, fraction).tip));
    // The tip follows the endpoint chord only on a straight command whose
    // rotaries hold still or that the controller interpolates at the tip.
    let linear_tip = matches!(movement.kind, MoveKind::Rapid | MoveKind::Linear)
        && (movement.interp == Interpolation::Tcp || !movement.has_rotary_motion());
    checker.check_motion(
        assembly,
        obstacles,
        movement.gauge_length,
        movement.from,
        movement.to,
        tip_at,
        movement.tip_speed_bound(machine),
        linear_tip,
    )
}

/// One tool's fixture contacts as findings, located in the part frame.
///
/// A run of consecutive chords that meet the same fixture with the same
/// part of the tool in one operation is one finding, at its first witness.
/// A contact is an error. A chord whose clearance could not be confirmed is
/// an inconclusive warning: nothing was found, so it is listed and does not
/// block.
pub fn fixture_findings(
    chords: &[Chord],
    contacts: &[Contact],
    context: &Context<'_>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut last: Option<(usize, Option<usize>, Option<(String, ComponentKind)>)> = None;
    for contact in contacts {
        let chord = &chords[contact.chord];
        let continues = last.as_ref().is_some_and(|(index, op, witness)| {
            index + 1 == contact.chord && *op == chord.op && *witness == contact.witness
        });
        last = Some((contact.chord, chord.op, contact.witness.clone()));
        if continues {
            continue;
        }
        let (code, class, severity, tool_part, body, detail) = match &contact.witness {
            Some((fixture, component)) => {
                let part = tool_part(*component);
                (
                    FIXTURE_CONTACT,
                    Class::Collision,
                    Severity::Error,
                    Some(part),
                    Some(Body::Fixture(fixture.clone())),
                    format!("{} contacts fixture '{fixture}'", part_name(part)),
                )
            }
            // A doubt with no contact found is worth a look and does not
            // hold the program (Gardner, 2026-12-09).
            None => (
                FIXTURE_CLEARANCE_UNRESOLVED,
                Class::Inconclusive,
                Severity::Warning,
                None,
                None,
                "Clearance from the fixtures could not be confirmed here".into(),
            ),
        };
        findings.push(Finding {
            setup: context.setup.map(str::to_owned),
            op: context.op(chord.op),
            at: Some(At {
                frame: Frame::Part,
                xyz: contact.point.to_array(),
            }),
            line: crate::line(chord.line),
            source: chord.source.map(|source| Span {
                span: source.span,
                index: source.index,
            }),
            t: Some(contact.time(chord)),
            tool_part,
            body,
            detail: Some(detail),
            ..Finding::new(code, class, severity)
        });
    }
    findings
}

/// One tool's gouges as findings, located on the part in the part frame.
///
/// A run of consecutive gouging chords in one operation is one finding, at
/// its deepest witness. An uncertified chord is an inconclusive warning: no gouge was found, so
/// it is listed and does not block.
pub fn gouge_findings(chords: &[Chord], gouges: &[Gouge], context: &Context<'_>) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let mut last: Option<(usize, Option<usize>, bool)> = None;
    for gouge in gouges {
        let chord = &chords[gouge.chord];
        let certain = gouge.depth.is_some();
        let continues = last.is_some_and(|(index, op, was_certain)| {
            index + 1 == gouge.chord && op == chord.op && was_certain == certain
        });
        last = Some((gouge.chord, chord.op, certain));
        if continues {
            let run = findings.last_mut().expect("a run has a first finding");
            if gouge.depth > run.observed {
                run.observed = gouge.depth;
                run.at = Some(At {
                    frame: Frame::Part,
                    xyz: gouge.point.to_array(),
                });
                run.t = Some(gouge.time(chord));
                run.line = crate::line(chord.line);
            }
            continue;
        }
        // A doubt with no gouge found is worth a look and does not hold the
        // program (Gardner, 2026-12-09). A gouge that was found does.
        let (code, class, severity, detail) = match gouge.depth {
            Some(_) => (crate::code::GOUGE, Class::Gouge, Severity::Error, None),
            None => (
                GOUGE_UNRESOLVED,
                Class::Inconclusive,
                Severity::Warning,
                // What is in doubt, and that it is a doubt: the place is the
                // finding's `at`, the tip on the move.
                Some(
                    "The cutting edges could not be confirmed clear of the part on this move; no gouge was found"
                        .to_owned(),
                ),
            ),
        };
        findings.push(Finding {
            setup: context.setup.map(str::to_owned),
            op: context.op(chord.op),
            at: Some(At {
                frame: Frame::Part,
                xyz: gouge.point.to_array(),
            }),
            line: crate::line(chord.line),
            source: chord.source.map(|source| Span {
                span: source.span,
                index: source.index,
            }),
            t: Some(gouge.time(chord)),
            observed: gouge.depth,
            limit: Some(context.tolerance),
            tool_part: Some(ToolPart::Cutter),
            body: Some(Body::Part),
            detail,
            ..Finding::new(code, class, severity)
        });
    }
    findings
}

/// A machine-body collision on a decoded move as a finding, located at the
/// programmed tip in the part frame. A collision is an error; a clearance
/// that could not be confirmed is an inconclusive warning.
pub fn machine_finding(
    collision: &MachineCollision,
    movement: &JointMove,
    context: &Context<'_>,
) -> Finding {
    let (first, second) = (&collision.first, &collision.second);
    let (code, class, severity, detail) = if collision.unresolved {
        (
            MACHINE_CLEARANCE_UNRESOLVED,
            Class::Inconclusive,
            Severity::Warning,
            format!("Clearance between {first} and {second} could not be confirmed"),
        )
    } else {
        (
            MACHINE_COLLISION,
            Class::Collision,
            Severity::Error,
            format!("{first} hits {second}"),
        )
    };
    Finding {
        setup: context.setup.map(str::to_owned),
        op: context.op(movement.op),
        at: Some(At {
            frame: Frame::Part,
            xyz: collision.tip.to_array(),
        }),
        line: crate::line(movement.line),
        source: movement.source.map(|source| Span {
            span: source.span,
            index: source.index,
        }),
        t: Some(movement.time_at(collision.fraction)),
        machine_part: Some(first.clone()),
        detail: Some(detail),
        ..Finding::new(code, class, severity)
    }
}

fn tool_part(component: ComponentKind) -> ToolPart {
    match component {
        ComponentKind::Cutter => ToolPart::Cutter,
        ComponentKind::Neck | ComponentKind::Shank => ToolPart::Shank,
        ComponentKind::Holder | ComponentKind::SpindleNose => ToolPart::Holder,
    }
}

fn part_name(part: ToolPart) -> &'static str {
    match part {
        ToolPart::Cutter => "Cutter",
        ToolPart::Shank => "Shank",
        ToolPart::Holder => "Holder",
    }
}

#[cfg(test)]
mod tests;
