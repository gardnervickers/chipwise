//! Sampled Voronoi skeletons with radii evaluated on the original boundary.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;
use spade::{ConstrainedDelaunayTriangulation, HasPosition, Point2 as SitePoint, Triangulation};

use crate::{GeomError, Point2};

use super::contour::norm;
use super::{Approximation, Component2, Contour2, Plane2dError, Region2, Result, Seg2};

/// A vertex of the skeleton and the radius of its inscribed circle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MedialVertex {
    /// Center in chart coordinates.
    pub point: Point2,
    /// Distance in millimetres to the original line/arc boundary.
    pub radius_mm: f64,
}

/// A maximal polyline between graph ends or junctions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MedialEdge {
    /// Indices into [MedialAxis::vertices] in traversal order. Cycles can
    /// repeat their first index at the end.
    pub vertex_indices: Vec<usize>,
}

/// A concave corner of an oriented region boundary.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MedialCorner {
    /// The sharp corner or the midpoint of a circular fillet.
    pub point: Point2,
    /// Local fillet radius in millimetres. Sharp corners have radius zero.
    pub radius_mm: f64,
}

/// A sampled medial graph with exact line/arc clearance at retained vertices.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MedialAxis {
    /// Chart vertices sorted by coordinates.
    pub vertices: Vec<MedialVertex>,
    /// Edges sorted by their vertex-index sequences.
    pub edges: Vec<MedialEdge>,
    /// Input approximation plus the boundary chord error and the maximum
    /// displacement when welding coincident Voronoi vertices. These are
    /// boundary and sampling quantities. Medial-graph topology and center
    /// displacement depend on the boundary geometry.
    pub approximation: Approximation,
    /// Maximum arc-length spacing of consecutive boundary sites in millimetres.
    /// Zero for a graph containing only exact circular components or no region.
    pub sample_spacing_mm: f64,
    corners: Vec<MedialCorner>,
}

impl MedialAxis {
    /// Returns the largest circle among the sampled vertices. Equal radii
    /// favor the first vertex in coordinate order.
    pub fn max_inscribed_circle(&self) -> Option<MedialVertex> {
        self.vertices
            .iter()
            .max_by(|a, b| largest_first(a, b))
            .copied()
    }

    /// Returns the vertices with three or more incident branches.
    pub fn branch_points(&self) -> Vec<&MedialVertex> {
        let mut degree = vec![0usize; self.vertices.len()];
        for edge in &self.edges {
            if edge.vertex_indices.len() >= 2 {
                for end in [edge.vertex_indices.first(), edge.vertex_indices.last()] {
                    if let Some(count) = end.and_then(|index| degree.get_mut(*index)) {
                        *count += 1;
                    }
                }
            }
        }
        self.vertices
            .iter()
            .zip(degree)
            .filter_map(|(p, degree)| (degree >= 3).then_some(p))
            .collect()
    }

    /// Returns concave corners with local radius strictly below a positive
    /// tool radius. These are candidates for pencil/rest strategies to check
    /// against the tool and nearby boundaries.
    pub fn corners_below_radius(&self, radius: f64) -> Vec<MedialCorner> {
        self.corners
            .iter()
            .copied()
            .filter(|corner| corner.radius_mm < radius)
            .collect()
    }
}

type Cdt = ConstrainedDelaunayTriangulation<BoundarySite>;

// Bound work on pathological resolution requests. The requested spacing is
// never silently increased to meet this limit.
const MAX_SITES: usize = 250_000;
const CONTACT_ANGLE_COS: f64 = 0.866_025_403_784_438_6; // 30 degrees

#[derive(Clone, Copy)]
struct BoundarySite {
    position: SitePoint<f64>,
    features: [usize; 2],
    shared: Option<usize>,
}

impl HasPosition for BoundarySite {
    type Scalar = f64;

    fn position(&self) -> SitePoint<f64> {
        self.position
    }
}

#[derive(Default)]
struct Skeleton {
    vertices: Vec<MedialVertex>,
    links: BTreeSet<[usize; 2]>,
}

impl Skeleton {
    fn finish(
        self,
        approximation: Approximation,
        sample_spacing_mm: f64,
        mut corners: Vec<MedialCorner>,
    ) -> MedialAxis {
        let mut order: Vec<_> = (0..self.vertices.len()).collect();
        order.sort_by(|&a, &b| point_order(self.vertices[a].point, self.vertices[b].point));
        let mut index = vec![0; order.len()];
        for (canonical, &original) in order.iter().enumerate() {
            index[original] = canonical;
        }
        let links = self
            .links
            .iter()
            .map(|[a, b]| undirected(index[*a], index[*b]))
            .collect();
        let edges = trace_edges(order.len(), links);
        corners.sort_by(|a, b| {
            point_order(a.point, b.point).then(a.radius_mm.total_cmp(&b.radius_mm))
        });
        MedialAxis {
            vertices: order.iter().map(|&i| self.vertices[i]).collect(),
            edges,
            approximation,
            sample_spacing_mm,
            corners,
        }
    }
}

/// Builds an interior skeleton from the dual of a constrained Delaunay
/// triangulation. Each boundary segment is sampled at a spacing of at most
/// `2 * tol`, with at least eight sites across the component scale.
///
/// A dual edge must have two distinguishable analytic boundary contacts near
/// its midpoint. Contacts separated by less than 30 degrees at the center
/// are treated as the same side. Terminal branches shorter than one site
/// spacing are pruned when their tips are farther than one spacing from the
/// original boundary. Isolated circular components use their exact centers.
///
/// The shape of the graph is resolution dependent. Each vertex's radius is
/// the analytic line/arc distance to the input region, satisfying the
/// `2 * tol` clearance accuracy bound at the retained point.
pub fn medial_axis(region: &Region2, tol: f64) -> Result<MedialAxis> {
    if !tol.is_finite() || tol <= 0.0 {
        return Err(GeomError::OutOfRange {
            what: "medial-axis tolerance",
            value: tol,
            min: f64::MIN_POSITIVE,
            max: f64::MAX,
        }
        .into());
    }

    let mut skeleton = Skeleton::default();
    let mut max_chord_error = 0.0f64;
    let mut max_weld_displacement = 0.0f64;
    let mut site_spacing = 0.0f64;
    let mut corners = Vec::new();
    let mut sites_used = 0;
    for component in region.components() {
        let bounds = component.outer.bounds();
        let scale = (bounds.max - bounds.min).max_element();
        let roundoff = 16.0 * f64::EPSILON * bounds.min.abs().max(bounds.max.abs()).max_element();
        if let Some((point, _)) = circular_contour(&component.outer, roundoff.min(tol))
            && component.holes.is_empty()
        {
            let radius_mm = region.signed_clearance(point);
            if radius_mm.is_finite() && radius_mm > 0.0 {
                skeleton.vertices.push(MedialVertex { point, radius_mm });
                continue;
            }
        }

        for contour in std::iter::once(&component.outer).chain(&component.holes) {
            collect_corners(contour, roundoff, &mut corners)?;
        }
        let chart = SamplingFrame {
            origin: bounds.min + (bounds.max - bounds.min) * 0.5,
            scale,
            roundoff,
        };
        let requested_spacing = (2.0 * tol).min(scale / 8.0);
        if !requested_spacing.is_finite() || requested_spacing <= chart.roundoff {
            return Err(Plane2dError::Resolution("medial-axis site spacing"));
        }
        let triangulation =
            triangulate(component, chart, requested_spacing, MAX_SITES - sites_used)?;
        sites_used += triangulation.cdt.num_constraints();
        site_spacing = site_spacing.max(triangulation.spacing);
        max_chord_error = max_chord_error.max(triangulation.chord_error);
        let welded = add_dual(&triangulation, chart, region, &mut skeleton)?;
        max_weld_displacement = max_weld_displacement.max(welded);
    }
    let mut approximation = region.approximation();
    approximation.chord_error_mm += max_chord_error;
    approximation.normalization_error_mm += max_weld_displacement;
    if !approximation.valid() {
        return Err(Plane2dError::Resolution(
            "medial-axis approximation accounting",
        ));
    }
    Ok(skeleton.finish(approximation, site_spacing, corners))
}

#[derive(Clone, Copy)]
struct SamplingFrame {
    origin: Point2,
    scale: f64,
    roundoff: f64,
}

impl SamplingFrame {
    fn site(self, point: Point2) -> SitePoint<f64> {
        let local = (point - self.origin) / self.scale;
        SitePoint::new(local.x, local.y)
    }

    fn point(self, site: SitePoint<f64>) -> Point2 {
        self.origin + Point2::new(site.x, site.y) * self.scale
    }
}

struct Samples {
    sites: Vec<BoundarySite>,
    constraints: Vec<[usize; 2]>,
    features: Vec<Seg2>,
    shared_features: Vec<Vec<usize>>,
    spacing: f64,
    chord_error: f64,
}

#[derive(Default)]
struct Junctions(BTreeMap<[u64; 2], usize>);

impl Junctions {
    fn add(&mut self, point: Point2, site: BoundarySite, samples: &mut Samples) -> usize {
        let key = point
            .to_array()
            .map(|x| if x == 0.0 { 0 } else { x.to_bits() });
        let index = samples.sites.len();
        let prior = *self.0.entry(key).or_insert(index);
        if prior == index {
            samples.sites.push(site);
        } else {
            // Sibling holes may meet at a vertex. Keep one CDT site with all
            // its incident analytic features so both branches can participate.
            let existing = &mut samples.sites[prior];
            let shared = *existing.shared.get_or_insert_with(|| {
                let i = samples.shared_features.len();
                samples.shared_features.push(existing.features.to_vec());
                i
            });
            samples.shared_features[shared].extend(site.features);
        }
        prior
    }
}

fn sample(
    component: &Component2,
    chart: SamplingFrame,
    spacing: f64,
    site_limit: usize,
) -> Result<Samples> {
    let mut samples = Samples {
        sites: Vec::new(),
        constraints: Vec::new(),
        features: Vec::new(),
        shared_features: Vec::new(),
        spacing: 0.0,
        chord_error: 0.0,
    };
    let mut junctions = Junctions::default();
    for contour in std::iter::once(&component.outer).chain(&component.holes) {
        let mut first = None;
        let mut prior = None;
        let feature_start = samples.features.len();
        let segments = contour.segments();
        for (i, &seg) in segments.iter().enumerate() {
            let previous = feature_start + (i + segments.len() - 1) % segments.len();
            let feature = feature_start + i;
            let length = seg.length();
            let angular_count = (seg.sweep().abs() / std::f64::consts::FRAC_PI_4).ceil();
            let count = (length / spacing).ceil().max(angular_count).max(1.0);
            let sites_used = samples.constraints.len() + usize::from(first.is_some());
            if !count.is_finite() || count > (site_limit - sites_used) as f64 {
                return Err(Plane2dError::Resolution("medial-axis boundary site limit"));
            }
            samples.features.push(seg);
            let step = length / count;
            samples.spacing = samples.spacing.max(step);
            if let Seg2::Arc { from, center, .. } = seg {
                let radius = norm(from - center);
                let sagitta = radius * (2.0 * (seg.sweep() / (4.0 * count)).sin().powi(2));
                samples.chord_error = samples.chord_error.max(sagitta);
            }
            for j in 0..count as usize {
                let point = seg.point_at(j as f64 / count);
                let site = BoundarySite {
                    position: chart.site(point),
                    features: [feature, if j == 0 { previous } else { feature }],
                    shared: None,
                };
                let index = if j == 0 {
                    junctions.add(point, site, &mut samples)
                } else {
                    let next = samples.sites.len();
                    samples.sites.push(site);
                    next
                };
                first.get_or_insert(index);
                if let Some(start) = prior.replace(index) {
                    samples.constraints.push([start, index]);
                }
            }
        }
        if let (Some(start), Some(end)) = (first, prior) {
            samples.constraints.push([end, start]);
        }
    }
    Ok(samples)
}

struct SampledTriangulation {
    cdt: Cdt,
    features: Vec<Seg2>,
    shared_features: Vec<Vec<usize>>,
    spacing: f64,
    chord_error: f64,
}

fn triangulate(
    component: &Component2,
    chart: SamplingFrame,
    mut spacing: f64,
    site_limit: usize,
) -> Result<SampledTriangulation> {
    // Chords across curved, closely spaced loops can cross even though the
    // original boundaries are disjoint. Refine and retry before giving up.
    for _ in 0..8 {
        if spacing <= chart.roundoff {
            break;
        }
        let samples = sample(component, chart, spacing, site_limit)?;
        let count = samples.sites.len();
        let constraints = samples.constraints.len();
        let mut conflicts = false;
        let cdt = Cdt::try_bulk_load_cdt(samples.sites, samples.constraints, |_| conflicts = true)
            .map_err(|_| Plane2dError::Kernel("medial-axis constrained triangulation"))?;
        if !conflicts && cdt.num_vertices() == count && cdt.num_constraints() == constraints {
            return Ok(SampledTriangulation {
                cdt,
                features: samples.features,
                shared_features: samples.shared_features,
                spacing: samples.spacing,
                chord_error: samples.chord_error,
            });
        }
        spacing *= 0.5;
    }
    Err(Plane2dError::Resolution("medial-axis boundary constraints"))
}

fn interior_faces(cdt: &Cdt) -> Result<Vec<bool>> {
    let mut adjacent = vec![Vec::new(); cdt.num_all_faces()];
    for edge in cdt.undirected_edges() {
        let directed = edge.as_directed();
        let [a, b] = [directed.face().index(), directed.rev().face().index()];
        let constrained = edge.is_constraint_edge();
        adjacent[a].push((b, constrained));
        adjacent[b].push((a, constrained));
    }
    let outer = cdt.outer_face().index();
    let mut interior = vec![None; adjacent.len()];
    interior[outer] = Some(false);
    let mut work = VecDeque::from([(outer, false)]);
    while let Some((a, side)) = work.pop_front() {
        for &(b, across_boundary) in &adjacent[a] {
            let next_side = side ^ across_boundary;
            match interior[b] {
                Some(prior) if prior != next_side => {
                    return Err(Plane2dError::Topology(
                        "medial-axis sampled boundary parity",
                    ));
                }
                Some(_) => {}
                None => {
                    interior[b] = Some(next_side);
                    work.push_back((b, next_side));
                }
            }
        }
    }
    Ok(interior
        .into_iter()
        .map(|side| side == Some(true))
        .collect())
}

fn add_dual(
    triangulation: &SampledTriangulation,
    chart: SamplingFrame,
    region: &Region2,
    skeleton: &mut Skeleton,
) -> Result<f64> {
    let cdt = &triangulation.cdt;
    let in_faces = interior_faces(cdt)?;
    let mut centers = vec![None; in_faces.len()];
    for face in cdt.inner_faces().filter(|face| in_faces[face.index()]) {
        let point = chart.point(face.circumcenter());
        if point.is_finite() {
            let radius_mm = region.signed_clearance(point);
            if radius_mm.is_finite() && radius_mm > 0.0 {
                centers[face.index()] = Some(MedialVertex { point, radius_mm });
            }
        }
    }

    let mut parents: Vec<_> = (0..centers.len()).collect();
    let mut candidate_links = Vec::new();
    for edge in cdt
        .undirected_edges()
        .filter(|edge| !edge.is_constraint_edge())
    {
        let directed = edge.as_directed();
        let [a, b] = [directed.face().index(), directed.rev().face().index()];
        let (Some(p), Some(q)) = (centers[a], centers[b]) else {
            continue;
        };
        let length = norm(p.point - q.point);
        if length <= chart.roundoff {
            let [i, j] = undirected(find(&mut parents, a), find(&mut parents, b));
            parents[j] = i;
            continue;
        }
        if !length.is_finite() {
            continue;
        }
        let midpoint = p.point.lerp(q.point, 0.5);
        let clearance = region.signed_clearance(midpoint);
        let sites = edge.vertices().map(|vertex| *vertex.data());
        if clearance > 0.0
            && distinct_contacts(midpoint, clearance, &sites, triangulation)
            && segment_inside(p, q, length, region, 0)
        {
            candidate_links.push([a, b]);
        }
    }

    let mut welded = 0.0f64;
    let links: BTreeSet<_> = candidate_links
        .into_iter()
        .filter_map(|[a, b]| {
            let [i, j] = [find(&mut parents, a), find(&mut parents, b)];
            let (p, q, representative_p, representative_q) =
                (centers[a]?, centers[b]?, centers[i]?, centers[j]?);
            if i == j {
                return None;
            }
            let displacement =
                norm(p.point - representative_p.point).max(norm(q.point - representative_q.point));
            if displacement > 0.0
                && !segment_inside(
                    representative_p,
                    representative_q,
                    norm(representative_p.point - representative_q.point),
                    region,
                    0,
                )
            {
                return None;
            }
            welded = welded.max(displacement);
            Some(undirected(i, j))
        })
        .collect();
    let links = prune_short_tips(links, &centers, triangulation.spacing);
    let mut indices = vec![None; centers.len()];
    if links.is_empty() {
        if let Some(largest) = centers.into_iter().flatten().max_by(largest_first) {
            skeleton.vertices.push(largest);
        } else {
            return Err(Plane2dError::Resolution(
                "medial-axis interior circumcenter",
            ));
        }
    } else {
        for [a, b] in links {
            for i in [a, b] {
                if let Some(vertex) = centers[i]
                    && indices[i].is_none()
                {
                    indices[i] = Some(skeleton.vertices.len());
                    skeleton.vertices.push(vertex);
                }
            }
            if let (Some(a), Some(b)) = (indices[a], indices[b]) {
                skeleton.links.insert(undirected(a, b));
            }
        }
    }
    Ok(welded)
}

fn distinct_contacts(
    center: Point2,
    radius: f64,
    sites: &[BoundarySite; 2],
    triangulation: &SampledTriangulation,
) -> bool {
    // A site is at most half a step from any point on its sampled run.
    // Compare analytic feature contacts to reject nearby samples that happen
    // to describe the same line or nearly the same point on a smooth curve.
    let incident = |i: usize| -> &[usize] {
        let site = &sites[i];
        if let Some(shared) = site.shared {
            &triangulation.shared_features[shared]
        } else if site.features[0] == site.features[1] {
            &site.features[..1]
        } else {
            &site.features
        }
    };
    for &a in incident(0) {
        for &b in incident(1) {
            if a == b {
                continue;
            }
            let x = triangulation.features[a].closest_point(center) - center;
            let y = triangulation.features[b].closest_point(center) - center;
            let (rx, ry) = (norm(x), norm(y));
            if rx > 0.0
                && ry > 0.0
                && rx.max(ry) <= radius + triangulation.spacing
                && (x / rx).dot(y / ry) <= CONTACT_ANGLE_COS
            {
                return true;
            }
        }
    }
    false
}

// Clearance is 1-Lipschitz. The open balls at the endpoints cover the whole
// segment when their radii sum to more than its length. Subdivide ambiguous
// segments and decline the edge if we cannot certify it lies in the region.
fn segment_inside(
    a: MedialVertex,
    b: MedialVertex,
    length: f64,
    region: &Region2,
    depth: u8,
) -> bool {
    if a.radius_mm + b.radius_mm > length {
        return true;
    }
    if depth == 12 {
        return false;
    }
    let point = a.point.lerp(b.point, 0.5);
    let radius_mm = region.signed_clearance(point);
    let mid = MedialVertex { point, radius_mm };
    radius_mm > 0.0
        && segment_inside(a, mid, norm(a.point - mid.point), region, depth + 1)
        && segment_inside(mid, b, norm(mid.point - b.point), region, depth + 1)
}

fn prune_short_tips(
    mut links: BTreeSet<[usize; 2]>,
    vertices: &[Option<MedialVertex>],
    spacing: f64,
) -> BTreeSet<[usize; 2]> {
    let neighbors = adjacency(vertices.len(), &links);
    for (tip, adjacent) in neighbors.iter().enumerate() {
        if adjacent.len() != 1 || vertices[tip].is_none_or(|p| p.radius_mm <= spacing) {
            continue;
        }
        let (mut a, mut b) = (tip, adjacent[0]);
        let mut length = 0.0;
        let mut path = Vec::new();
        while let (Some(p), Some(q)) = (vertices[a], vertices[b]) {
            length += norm(p.point - q.point);
            if length >= spacing {
                break;
            }
            path.push(undirected(a, b));
            if neighbors[b].len() >= 3 {
                for link in path {
                    links.remove(&link);
                }
                break;
            }
            let Some(&next) = neighbors[b].iter().find(|&&next| next != a) else {
                break;
            };
            (a, b) = (b, next);
        }
    }
    links
}

fn trace_edges(vertex_count: usize, mut links: BTreeSet<[usize; 2]>) -> Vec<MedialEdge> {
    let neighbors = adjacency(vertex_count, &links);
    let mut edges = Vec::new();
    for (a, adjacent) in neighbors.iter().enumerate() {
        if adjacent.len() != 2 {
            for &b in adjacent {
                if links.contains(&undirected(a, b)) {
                    edges.push(trace_edge(a, b, &neighbors, &mut links));
                }
            }
        }
    }
    while let Some(&[a, b]) = links.first() {
        edges.push(trace_edge(a, b, &neighbors, &mut links));
    }
    edges.sort_by(|a, b| a.vertex_indices.cmp(&b.vertex_indices));
    edges
}

fn trace_edge(
    mut a: usize,
    mut b: usize,
    neighbors: &[Vec<usize>],
    links: &mut BTreeSet<[usize; 2]>,
) -> MedialEdge {
    let mut path = vec![a];
    while links.remove(&undirected(a, b)) {
        path.push(b);
        if let [left, right] = neighbors[b].as_slice() {
            (a, b) = (b, if *left == a { *right } else { *left });
        } else {
            break;
        }
    }
    if path.last() < path.first() {
        path.reverse();
    }
    MedialEdge {
        vertex_indices: path,
    }
}

fn adjacency(vertex_count: usize, links: &BTreeSet<[usize; 2]>) -> Vec<Vec<usize>> {
    let mut neighbors = vec![Vec::new(); vertex_count];
    for &[a, b] in links {
        neighbors[a].push(b);
        neighbors[b].push(a);
    }
    neighbors
}

fn undirected(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}

fn find(parents: &mut [usize], mut index: usize) -> usize {
    while parents[index] != index {
        parents[index] = parents[parents[index]];
        index = parents[index];
    }
    index
}

fn largest_first(a: &MedialVertex, b: &MedialVertex) -> Ordering {
    a.radius_mm
        .total_cmp(&b.radius_mm)
        .then(point_order(b.point, a.point))
}

fn point_order(a: Point2, b: Point2) -> Ordering {
    a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
}

fn circular_contour(contour: &Contour2, roundoff: f64) -> Option<(Point2, f64)> {
    let segments = contour.segments();
    let &Seg2::Arc {
        from, center, ccw, ..
    } = segments.first()?
    else {
        return None;
    };
    let radius = norm(from - center);
    let mut length = 0.0;
    for &seg in segments {
        let Seg2::Arc {
            from,
            center: c,
            ccw: direction,
            ..
        } = seg
        else {
            return None;
        };
        if norm(c - center) > roundoff
            || (norm(from - c) - radius).abs() > roundoff
            || ccw != direction
        {
            return None;
        }
        length += seg.length();
    }
    ((length - std::f64::consts::TAU * radius).abs() <= std::f64::consts::TAU * roundoff)
        .then_some((center, radius))
}

fn collect_corners(
    contour: &Contour2,
    roundoff: f64,
    corners: &mut Vec<MedialCorner>,
) -> Result<()> {
    if circular_contour(contour, roundoff).is_some() {
        return Ok(());
    }
    let segments = contour.segments();
    for (i, &seg) in segments.iter().enumerate() {
        let previous = segments[(i + segments.len() - 1) % segments.len()];
        let incoming = previous.tangent_at(1.0)?.get();
        let outgoing = seg.tangent_at(0.0)?.get();
        // Ignore a sign due solely to the roundoff of evaluating two tangents.
        if incoming.perp_dot(outgoing) < -128.0 * f64::EPSILON {
            corners.push(MedialCorner {
                point: seg.from(),
                radius_mm: 0.0,
            });
        }
        if let Seg2::Arc {
            from,
            center,
            ccw: false,
            ..
        } = seg
        {
            corners.push(MedialCorner {
                point: seg.point_at(0.5),
                radius_mm: norm(from - center),
            });
        }
    }
    Ok(())
}
