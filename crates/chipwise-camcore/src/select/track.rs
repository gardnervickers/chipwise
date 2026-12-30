//! A directed contact track is the lift of the segment between two drive
//! witnesses, not the projection of a line between the cutter centres.
//! Locate and the swept checker own the accuracy and safety of those centres.
//! This module only restricts a cut. It cannot turn a miss into a hit.

use super::*;
use chipwise_geom::{Aabb3, Bvh};
use chipwise_toolpath::Contact;
use std::collections::{BTreeMap, BTreeSet};

mod crossover;
pub(crate) use crossover::Crossover;

/// One oriented mesh chord bound to a placed trim. Vertex indices refer to
/// the physical mesh, in traversal order with the face interior on the left.
/// The deviation encloses the *entire* corresponding source subcurve.
#[derive(Clone, Debug, Serialize)]
pub struct TrimChord {
    /// Directed edge on the indexed drive.
    pub vertices: [u32; 2],
    /// Owner of this occurrence.
    pub face: FaceId,
    /// Placed edge identity. Equal identities alone do not establish a join.
    pub edge: usize,
    /// Opposite occurrence on the same solid, absent for an exposed edge.
    pub mate: Option<FaceId>,
    /// One-sided outward normal of the incident drive facet.
    pub normal: Unit3,
    /// Maximum displacement from the source in mm.
    pub deviation: f64,
    /// For a circular trim on a plane, the exact centre and radius.
    pub planar_circle: Option<(Point3, f64)>,
}

/// Trim evidence for a surface pattern. Absent STEP evidence differs from
/// an authoritative mesh supplied by a mesh-only client.
#[derive(Debug, Serialize)]
pub struct ContactDomain {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) crossover_mm: Option<f64>,
    physical: usize,
    unknown: BTreeSet<FaceId>,
    edges: BTreeMap<(FaceId, [u32; 2]), TrimChord>,
    max_deviation: f64,
}

impl ContactDomain {
    /// The indexed, oriented mesh itself is the authority.
    pub const MESH: Self = Self {
        crossover_mm: None,
        physical: usize::MAX,
        unknown: BTreeSet::new(),
        edges: BTreeMap::new(),
        max_deviation: 0.,
    };

    /// Extend the upper slope limit of a fixed-axis planar contact selection.
    /// The positive distance caps the path on connected, eligible mesh facets
    /// from a shared edge between the two slope bands. Sparse edge sampling,
    /// row spacing, trimming and access can leave less overlap. Requires
    /// an upper slope below 90 degrees, no virtual patches, height or chart
    /// boundaries, and only face exclusions. Zero disables the extension.
    pub fn with_crossover(mut self, width_mm: f64) -> Self {
        self.crossover_mm = (width_mm != 0.).then_some(width_mm);
        self
    }

    /// Mesh authority for pass generators without source geometry.
    pub fn mesh() -> &'static Self {
        static MESH: ContactDomain = ContactDomain::MESH;
        &MESH
    }

    /// Whether the declared contact domain has a usable trim binding.
    pub fn is_bound(&self, face: FaceId) -> bool {
        !self.unknown.contains(&face)
    }

    /// Source trim occurrences for a physical mesh with appended virtual
    /// extensions. Faces with incomplete boundary coverage must be named.
    pub fn placed(physical: usize, chords: Vec<TrimChord>, mut unknown: BTreeSet<FaceId>) -> Self {
        let mut edges = BTreeMap::new();
        let mut max_deviation = 0_f64;
        for chord in chords {
            let face = chord.face;
            if !chord.deviation.is_finite() || chord.deviation < 0. {
                unknown.insert(face);
                continue;
            }
            max_deviation = max_deviation.max(chord.deviation);
            if edges.insert((face, chord.vertices), chord).is_some() {
                unknown.insert(face);
            }
        }
        Self {
            crossover_mm: None,
            physical,
            unknown,
            edges,
            max_deviation,
        }
    }
}

/// A trim break must never be offered to the linker as an adjacent pair
/// of adaptive contact samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackBreak {
    /// No continuous lift on the drive.
    Gap,
    /// More than one branch, or incompatible one-sided orientations.
    Fold,
    /// Missing mate, unbound trim or displacement reaches a scope boundary.
    Source,
    /// The lift could not be enclosed within the contact share.
    Unresolved,
    /// Interior on an unselected face.
    Outside,
    /// Contact crosses the requested slope limit.
    Slope,
    /// Contact crosses the requested height limit.
    Height,
    /// Protected contact.
    Protected,
}

#[derive(Clone, Copy, Debug)]
struct Span {
    tri: u32,
    face: FaceId,
    normal: Unit3,
    range: [f64; 2],
    heights: [f64; 2],
    // Edges on which the entire span lies, or at its directed ends.
    edges: [[u32; 2]; 3],
    crosses: [Option<f64>; 3],
}

impl Span {
    fn at(&self, t: f64) -> f64 {
        let [a, b] = self.heights;
        a + (b - a) * t
    }
    fn includes(&self, t: f64) -> bool {
        self.range[0] <= t && self.range[1] >= t
    }
}

/// Intersect three directed half-planes after parallel projection. Compute
/// each edge equation in canonical index order so the two occurrences give
/// bit-identical event parameters, including after reversal of triangle order.
fn clip(mesh: &TriMesh, tri: u32, line: [Point3; 2], axis: Point3, pad: f64) -> Option<Span> {
    let ids = mesh.triangles()[tri as usize];
    let normal = mesh.triangle_normal(tri)?;
    let n = normal.get();
    let cosine = n.dot(axis);
    if cosine <= 128. * f64::EPSILON {
        return None;
    }
    let anchor = mesh.vertices()[ids[0] as usize];
    let heights = line.map(|p| (anchor - p).dot(n) / cosine);
    let edges = std::array::from_fn(|i| [ids[i], ids[(i + 1) % 3]]);
    let mut crosses = [None; 3];
    let [mut lo, mut hi] = [0_f64, 1_f64];
    let travel = (line[1] - line[0]).cross(axis);
    let vertex = |p: Point3| {
        let rel = (p - line[0]).cross(axis);
        let t = rel.dot(travel) / travel.length_squared();
        (t > 0. && t < 1. && (rel - travel * t).length() <= pad).then_some(t)
    };
    for (i, [a, b]) in edges.into_iter().enumerate() {
        let p = mesh.vertices()[a.min(b) as usize];
        let d = mesh.vertices()[a.max(b) as usize] - p;
        let left = axis.cross(d);
        let threshold = pad * left.length();
        let [u, v] = line.map(|q| {
            let value = (q - p).dot(left);
            if value.abs() <= threshold {
                0.
            } else if a < b {
                value
            } else {
                -value
            }
        });
        if u < 0. && v < 0. {
            return None;
        }
        if u == 0. && v == 0. {
            continue;
        }
        // Edge equations meeting a vertex can round in opposite directions.
        // Use the very same projected vertex parameter in each incident face.
        let t = if u * v < 0. {
            vertex(p)
                .or_else(|| vertex(mesh.vertices()[a.max(b) as usize]))
                .unwrap_or(u / (u - v))
        } else {
            u / (u - v)
        };
        crosses[i] = Some(t);
        if u < 0. || (u == 0. && v > 0.) {
            lo = lo.max(t);
        }
        if v < 0. || (v == 0. && u > 0.) {
            hi = hi.min(t);
        }
        if lo > hi {
            return None;
        }
    }
    Some(Span {
        tri,
        face: mesh.face_of()[tri as usize],
        normal,
        range: [lo, hi],
        heights,
        edges,
        crosses,
    })
}

fn shared(a: Span, b: Span, at: Option<f64>) -> Option<[u32; 2]> {
    for (i, [u, v]) in a.edges.into_iter().enumerate() {
        if a.crosses[i].is_some() && a.crosses[i] != at {
            continue;
        }
        if let Some(j) = b.edges.iter().position(|e| *e == [v, u])
            && (b.crosses[j].is_none() || b.crosses[j] == at)
        {
            return Some([u, v]);
        }
    }
    None
}

impl ContactDomain {
    fn matched(&self, a: FaceId, b: FaceId, [u, v]: [u32; 2]) -> bool {
        self.physical == usize::MAX
            || a == b
            || matches!((self.edges.get(&(a,[u,v])),self.edges.get(&(b,[v,u]))),
             (Some(left),Some(right)) if left.edge==right.edge && left.mate==Some(b) && right.mate==Some(a))
    }

    fn join(&self, a: Span, b: Span, at: Option<f64>) -> Result<(), TrackBreak> {
        if a.tri == b.tri {
            return Ok(());
        }
        let [u, v] = shared(a, b, at).ok_or(TrackBreak::Gap)?;
        // A track *on* a crease can belong to either incident surface.
        // Crossing from one side to the other needs a regular lift.
        if at.is_some() && a.normal.get().dot(b.normal.get()) <= 0. {
            return Err(TrackBreak::Fold);
        }
        if (a.tri as usize) < self.physical
            && (b.tri as usize) < self.physical
            && !self.matched(a.face, b.face, [u, v])
        {
            return Err(TrackBreak::Source);
        }
        Ok(())
    }
}

/// Scratch belongs to one directed pass. There is no shared mutable cache,
/// and no dependence on the order in which passes reach the resolver.
#[derive(Default)]
pub(crate) struct Track {
    nearby: Vec<u32>,
    spans: Vec<Span>,
    guards: Vec<(FaceId, [u32; 2])>,
    events: Vec<f64>,
}

impl Track {
    /// Interior trim events where a translating cutter keeps a single
    /// support vector. Never introduce a sample on an unsupported interval.
    /// Adjacent accepted intervals keep their original join proof.
    pub(crate) fn trim_events(
        &self,
        ends: [&chipwise_toolpath::PoseSample; 2],
        target: &Target,
        levels: &[f64],
    ) -> Vec<(f64, FaceId)> {
        let [a, b] = ends;
        let (Some(x), Some(y)) = (a.contact, b.contact) else {
            return Vec::new();
        };
        let pad = 128. * f64::EPSILON * a.tip.abs().max(b.tip.abs()).max_element().max(1.);
        if a.axis != b.axis
            || (a.tip - x.point).distance(b.tip - y.point) > pad
            || self.spans.iter().any(|s| {
                s.range.iter().any(|&t| s.at(t).abs() > pad)
                    || s.normal.get().distance(x.normal.get()) > 1e-10
                    || s.normal.get().distance(y.normal.get()) > 1e-10
            })
        {
            return Vec::new();
        }
        let mut events = Vec::new();
        let mut previous = None;
        for event in self.events.windows(2) {
            let owner = self
                .spans
                .iter()
                .filter(|s| s.includes(event[0]) && s.includes(event[1]))
                .filter(|s| match target {
                    Target::WholePart => true,
                    Target::Faces(faces) => faces.contains(&s.face),
                })
                .map(|s| s.face)
                .min();
            if event[0] > 0.
                && previous.is_some() != owner.is_some()
                && let Some(face) = previous.or(owner)
            {
                events.push((event[0], face));
            }
            if let Some(face) = owner {
                for &t in levels {
                    if t >= event[0] && t <= event[1] && t > 0. && t < 1. {
                        events.push((t, face));
                    }
                }
            }
            previous = owner;
        }
        events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        events.dedup_by(|a, b| a.0 == b.0);
        events
    }

    // A ball rolling around a concave opening witnesses consecutive points
    // *on* the rim. The chord between them may cross the void. A shared,
    // ordered source arc supplies a different lift, limited to these two
    // incident trim chords. An interior witness cannot trigger this rule.
    fn rim(
        &self,
        domain: &ContactDomain,
        mesh: &TriMesh,
        ends: [Contact; 2],
        pad: f64,
        limit: f64,
        eligible: &mut impl FnMut(
            FaceId,
            Unit3,
            [Point3; 2],
            f64,
            Option<u32>,
        ) -> Result<(), TrackBreak>,
    ) -> Result<bool, TrackBreak> {
        let line = ends.map(|p| p.point);
        let at = |p: Point3, trim: &TrimChord| {
            let [a, b] = trim.vertices.map(|i| mesh.vertices()[i as usize]);
            let d = b - a;
            let t = ((p - a).dot(d) / d.length_squared()).clamp(0., 1.);
            p.distance(a.lerp(b, t)) <= pad
        };
        for key in &self.guards {
            let a = &domain.edges[key];
            if !domain.is_bound(a.face) || !at(line[0], a) {
                continue;
            }
            let Some((center, radius)) = a.planar_circle else {
                continue;
            };
            if ends
                .iter()
                .all(|x| x.normal.get().cross(a.normal.get()).length() < 1e-10)
            {
                continue;
            }
            for next in &self.guards {
                let b = &domain.edges[next];
                if key.0 != next.0
                    || a.edge != b.edge
                    || a.planar_circle != b.planar_circle
                    || !at(line[1], b)
                {
                    continue;
                }
                // A strict lift of a rim contact can follow one chord or a
                // consecutive pair. Reversing travel reverses that chain.
                let joint = if key == next {
                    None
                } else if key.1[0] == next.1[1] {
                    Some(key.1[0])
                } else if key.1[1] == next.1[0] {
                    Some(key.1[1])
                } else {
                    continue;
                };
                let [p, q] = line;
                let d = q - p;
                if let Some(vertex) = joint {
                    let v = mesh.vertices()[vertex as usize];
                    let t = (v - p).dot(d) / d.length_squared();
                    if !(0.0..=1.).contains(&t) || v.distance(p.lerp(q, t)) > limit {
                        continue;
                    }
                }
                let normal = a.normal;
                let owner = a.face;
                // These stations are on the indexed coedge, so the
                // correspondence to the source edge is single-valued. Only
                // deviation *on the drive* spends contact allowance. Carry
                // the source edge enclosure separately for limit decisions.
                let expansion = a.deviation.max(b.deviation);
                if expansion >= radius
                    || (p - center).dot(q - center) <= 0.
                    || self
                        .spans
                        .iter()
                        .any(|s| s.face != owner && Some(s.face) != a.mate)
                    || ends
                        .iter()
                        .any(|x| x.normal.get().dot(normal.get()) < -1e-10)
                {
                    continue;
                }
                // Enclose the whole source arc on its actual pair of chords.
                // A radial minimum or slope extremum can be strictly inside
                // either chord, even when every corner box is eligible.
                let middle = joint.map_or(q, |id| mesh.vertices()[id as usize]);
                let covered =
                    eligible(owner, normal, [p, middle], expansion, None).and_then(|()| {
                        if joint.is_some() {
                            eligible(owner, normal, [middle, q], expansion, None)
                        } else {
                            Ok(())
                        }
                    });
                match covered {
                    Err(TrackBreak::Outside) => continue,
                    Err(TrackBreak::Height | TrackBreak::Slope) if expansion > 0. => {
                        // The chord alone has no authority to resolve this rim.
                        return Err(TrackBreak::Source);
                    }
                    Err(reason) => return Err(reason),
                    Ok(()) => {}
                }
                if let Some(id) = a.mate
                    && eligible(id, normal, line, 0., None) == Err(TrackBreak::Protected)
                {
                    return Err(TrackBreak::Protected);
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn trace(
        &mut self,
        domain: &ContactDomain,
        bvh: &Bvh<'_>,
        ends: [Contact; 2],
        limit: f64,
        mut eligible: impl FnMut(FaceId, Unit3, [Point3; 2], f64, Option<u32>) -> Result<(), TrackBreak>,
    ) -> Result<(), TrackBreak> {
        let mesh = bvh.mesh();
        let line = ends.map(|c| c.point);
        let [p, q] = line;
        let axis = Unit3::new(ends[0].normal.get() + ends[1].normal.get())
            .ok_or(TrackBreak::Fold)?
            .get();
        let pad = 128. * f64::EPSILON * p.abs().max(q.abs()).max_element().max(1.);
        if !limit.is_finite() || limit <= pad {
            return Err(TrackBreak::Unresolved);
        }
        self.nearby.clear();
        self.spans.clear();
        self.events.clear();
        self.guards.clear();
        self.events.extend([0., 1.]);
        bvh.triangles_in_aabb(
            &Aabb3::from_points(line).expanded(limit + pad + domain.max_deviation),
            &mut self.nearby,
        )
        .map_err(|_| TrackBreak::Unresolved)?;
        for &tri in &self.nearby {
            if domain.max_deviation > 0. && (tri as usize) < domain.physical {
                let [a, b, c] = mesh.triangles()[tri as usize];
                let face = mesh.face_of()[tri as usize];
                for edge in [[a, b], [b, c], [c, a]] {
                    let key = (face, edge);
                    if domain.edges.get(&key).is_some_and(|e| e.deviation > 0.) {
                        self.guards.push(key);
                    }
                }
            }
            let Some(s) = clip(mesh, tri, line, axis, pad) else {
                continue;
            };
            let [a, b] = s.range.map(|t| s.at(t));
            if a.min(b) > limit + pad || a.max(b) < -limit - pad {
                continue;
            }
            if !a.is_finite() || !b.is_finite() || self.spans.len() >= 256 {
                return Err(TrackBreak::Unresolved);
            }
            self.events.extend(s.range);
            self.spans.push(s);
        }
        if self.rim(domain, mesh, ends, pad, limit, &mut eligible)? {
            return Ok(());
        }
        self.events.sort_unstable_by(f64::total_cmp);
        self.events.dedup();
        let mut prior = None;
        for event in self.events.windows(2) {
            let [lo, hi] = [event[0], event[1]];
            let mut owner = None;
            let mut rejected = TrackBreak::Gap;
            let mut incident = None;
            for &s in &self.spans {
                if !s.includes(lo) || !s.includes(hi) {
                    continue;
                }
                let heights = [s.at(lo), s.at(hi)];
                if heights[0].abs().max(heights[1].abs()) > limit {
                    return Err(TrackBreak::Unresolved);
                }
                if (lo == 0. && heights[0].abs() > pad) || (hi == 1. && heights[1].abs() > pad) {
                    return Err(TrackBreak::Fold);
                }
                if let Some(other) = incident {
                    // Coincident interiors are allowed only on the same
                    // oriented edge. Proximity in the contact band is not a join.
                    domain.join(other, s, None).map_err(|_| TrackBreak::Fold)?;
                }
                incident = Some(s);
                let run = [lo, hi].map(|t| p.lerp(q, t) + axis * s.at(t));
                if let Err(cause) = eligible(s.face, s.normal, run, 0., Some(s.tri)) {
                    if cause == TrackBreak::Protected {
                        return Err(cause);
                    }
                    rejected = cause;
                    continue;
                }
                if domain.unknown.contains(&s.face) && (s.tri as usize) < domain.physical {
                    return Err(TrackBreak::Source);
                }
                if owner.is_none_or(|old: Span| (s.face, s.tri) < (old.face, old.tri)) {
                    owner = Some(s);
                }
            }
            let owner = owner.ok_or(rejected)?;
            if (owner.tri as usize) < domain.physical {
                let run = [lo, hi].map(|t| p.lerp(q, t) + axis * owner.at(t));
                for &key in &self.guards {
                    if key.0 != owner.face {
                        continue;
                    }
                    let trim = &domain.edges[&key];
                    if let Some(neighbor) = trim.mate
                        && !domain.unknown.contains(&neighbor)
                        && let Some(other) = domain.edges.get(&(neighbor, [key.1[1], key.1[0]]))
                        && other.edge == trim.edge
                        && other.mate == Some(owner.face)
                        && eligible(neighbor, other.normal, run, 0., None).is_ok()
                    {
                        continue;
                    }
                    trim.check(mesh, run, owner.normal, pad)?;
                }
            }
            if let Some(previous) = prior {
                if let Err(reason) = domain.join(previous, owner, Some(lo)) {
                    // At a vertex the entering and leaving triangles may be
                    // separated by a fan of zero-width incident spans. Each
                    // step still owes the ordinary oriented trim proof.
                    if reason != TrackBreak::Gap {
                        return Err(reason);
                    }
                    let point = p.lerp(q, lo) + axis * owner.at(lo);
                    let mut fan = vec![previous];
                    let mut i = 0;
                    while i < fan.len() && domain.join(fan[i], owner, Some(lo)).is_err() {
                        for &s in &self.spans {
                            if s.range == [lo, lo]
                                && !fan.iter().any(|v| v.tri == s.tri)
                                && (s.at(lo) - owner.at(lo)).abs() <= pad
                                && (s.tri as usize >= domain.physical || domain.is_bound(s.face))
                                && domain.join(fan[i], s, Some(lo)).is_ok()
                                && eligible(s.face, s.normal, [point; 2], 0., Some(s.tri)).is_ok()
                            {
                                fan.push(s);
                            }
                        }
                        i += 1;
                    }
                    if i == fan.len() {
                        return Err(reason);
                    }
                }
            }
            prior = Some(owner);
        }
        Ok(())
    }
}

impl TrimChord {
    fn check(
        &self,
        mesh: &TriMesh,
        run: [Point3; 2],
        normal: Unit3,
        pad: f64,
    ) -> Result<(), TrackBreak> {
        let [a, b] = self.vertices.map(|id| mesh.vertices()[id as usize]);
        let [p, q] = run;
        let d = b - a;
        let e = q - p;
        let left = normal.get().cross(d);
        // Separating projections reject the entire swept uncertainty tube.
        // Missing a separating axis can only cause a local refusal.
        for axis in [left, d, e, e.cross(normal.get()), d.cross(e), normal.get()] {
            let bound = (self.deviation + pad) * axis.length();
            let [x, y, z] = [p - a, q - a, d].map(|v| v.dot(axis));
            if x.max(y) < z.min(0.) - bound || x.min(y) > z.max(0.) + bound {
                return Ok(());
            }
        }
        if let Some((center, radius)) = self.planar_circle {
            let side = (center - a).dot(left);
            let [x, y] = [p, q].map(|p| p.distance(center));
            if side > pad * left.length() && x.max(y) < radius - pad {
                return Ok(());
            }
            let t = if e.length_squared() == 0. {
                0.
            } else {
                ((center - p).dot(e) / e.length_squared()).clamp(0., 1.)
            };
            if side < -pad * left.length() && p.lerp(q, t).distance(center) > radius + pad {
                return Ok(());
            }
        }
        Err(TrackBreak::Source)
    }
}

#[cfg(test)]
mod tests;
