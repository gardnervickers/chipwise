use super::{Refusal, XY};
use chipwise_geom::{Point2, Region2, Seg2};

type Paths = Vec<Vec<XY>>;

fn inside(region: &Region2, a: XY, b: XY) -> bool {
    let line = Seg2::Line {
        from: Point2::from_array(a),
        to: Point2::from_array(b),
    };
    region
        .segment_intervals(line)
        .is_ok_and(|ranges| matches!(ranges.as_slice(), [r] if r.start == 0. && r.end == 1.))
}

/// Generate alternating contact rows for a bidirectional polygonal operation.
/// The caller supplies a filled region in part XY, pitch in mm, angle in
/// radians from +X and a total budget for scan lines plus row fragments.
/// Each component is spaced independently. A narrow component may have no
/// interior row. Rim cuts are separate and are never added here.
///
/// With blending enabled, replace eligible row ends by a polygonal turn
/// only if every chord lies in the filled region under Region2's numerical
/// tolerance. An uncertain turn leaves the rows separate. This tests contact
/// XY only. It does not bound a cutter footprint, projection error or scallop.
/// Circular rims require an explicit polygonal approximation by the caller.
pub fn zigzag(
    region: &Region2,
    pitch: f64,
    angle: f64,
    blend: bool,
    budget: usize,
) -> Result<Vec<Vec<XY>>, Refusal> {
    generate(region, pitch, angle, blend, None, budget)
}

/// Generate blended rows with fewer chords inside each approved turn.
/// Retain the first and last chords. Bound the change from the original
/// polygonal turn in the contact plane by `max_shift_mm`. This is an
/// independent geometry choice, not a bound on the machined surface.
/// As with [zigzag], verify the complete posted sweep for coverage.
pub fn zigzag_compact(
    region: &Region2,
    pitch: f64,
    angle: f64,
    max_shift_mm: f64,
    budget: usize,
) -> Result<Paths, Refusal> {
    if !(max_shift_mm.is_finite() && max_shift_mm > 0.) {
        return Err(Refusal::InvalidSpacing);
    }
    generate(region, pitch, angle, true, Some(max_shift_mm), budget)
}

fn generate(
    region: &Region2,
    pitch: f64,
    angle: f64,
    blend: bool,
    shift: Option<f64>,
    mut budget: usize,
) -> Result<Paths, Refusal> {
    if !(pitch.is_finite() && pitch > 0. && angle.is_finite()) {
        return Err(Refusal::InvalidSpacing);
    }
    let mut all = vec![];
    for component in region.components() {
        let mut loops = Vec::new();
        for contour in std::iter::once(&component.outer).chain(&component.holes) {
            let mut rim = Vec::new();
            for segment in contour.segments() {
                let Seg2::Line { from, .. } = segment else {
                    return Err(Refusal::CurvedRim);
                };
                rim.push(from.to_array());
            }
            rim.push(*rim.first().ok_or(Refusal::InvalidRim)?);
            loops.push(rim);
        }
        all.extend(rows(
            region,
            loops,
            pitch,
            angle,
            blend,
            shift,
            &mut budget,
        )?);
    }
    Ok(all)
}

fn rows(
    region: &Region2,
    loops: Paths,
    pitch: f64,
    angle: f64,
    blend: bool,
    shift: Option<f64>,
    budget: &mut usize,
) -> Result<Paths, Refusal> {
    let (s, c) = chipwise_trig::sin_cos(angle);
    let xy = |[u, v]: XY| [u * c - v * s, u * s + v * c];
    let rims: Paths = loops
        .into_iter()
        .map(|p| {
            p.into_iter()
                .map(|[x, y]| [x * c + y * s, y * c - x * s])
                .collect()
        })
        .collect();
    let lo = rims[0].iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let hi = rims[0]
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max);
    let count = ((hi - lo) / pitch).ceil();
    if count >= usize::MAX as f64 {
        return Err(Refusal::RasterLimit);
    }
    let n = count as usize;
    *budget = budget
        .checked_sub(n.saturating_sub(1))
        .ok_or(Refusal::RasterLimit)?;
    let mut paths: Paths = vec![];
    let mut prev = Vec::<(f64, f64, usize)>::new();
    for i in 1..n {
        let v = lo + (hi - lo) * i as f64 / n as f64;
        let mut hits = vec![];
        for edge in rims.iter().flat_map(|p| p.windows(2)) {
            let [a, b] = edge[0];
            let [d, e] = edge[1];
            if (b > v) != (e > v) {
                hits.push(a + (d - a) * (v - b) / (e - b))
            }
        }
        hits.sort_by(f64::total_cmp);
        if !hits.len().is_multiple_of(2) {
            return Err(Refusal::InvalidRim);
        }
        let mut next = vec![];
        for pair in hits.chunks_exact(2) {
            let (l, r) = (pair[0], pair[1]);
            if r == l {
                continue;
            }
            if r - l <= super::EPS {
                return Err(Refusal::InvalidPass);
            }
            *budget = budget.checked_sub(1).ok_or(Refusal::RasterLimit)?;
            if !inside(region, xy([l, v]), xy([r, v])) {
                return Err(Refusal::InvalidPass);
            }
            let (from, to, sign) = if i % 2 == 1 { (l, r, 1.) } else { (r, l, -1.) };
            let mut id = paths.len();
            if blend && let Some(j) = prev.iter().position(|&(a, b, _)| l < b && a < r) {
                let (_, _, k) = prev.remove(j);
                let p = &mut paths[k];
                let [x, y] = *p.last().unwrap();
                let h = 0.4 * pitch;
                if (x - from).abs() < 2. * pitch
                    && (p[p.len() - 2][0] - x).abs() > h
                    && r - l > 2. * h
                {
                    // Tangent cubic with handles on the old and new boundary.
                    let turn: [XY; 13] = std::array::from_fn(|j| {
                        let t = j as f64 / 12.;
                        let u = 1. - t;
                        let w = t * t * (3. - 2. * t);
                        [
                            x * (1. - w) + from * w + sign * h * (u * u * u + t * t * t),
                            y * (1. - w) + v * w,
                        ]
                    });
                    if turn.windows(2).all(|w| inside(region, xy(w[0]), xy(w[1]))) {
                        p.pop();
                        if let Some(limit) = shift {
                            let points = turn.map(xy);
                            let keep = compact(region, &points, limit);
                            p.extend(
                                turn.into_iter()
                                    .zip(keep)
                                    .filter_map(|(q, k)| k.then_some(q)),
                            );
                        } else {
                            p.extend(turn);
                        }
                        p.push([to, v]);
                        id = k;
                    }
                }
            }
            if id == paths.len() {
                paths.push(vec![[from, v], [to, v]])
            }
            next.push((l, r, id));
        }
        prev = next;
    }
    Ok(paths
        .into_iter()
        .map(|p| p.into_iter().map(xy).collect())
        .collect())
}

// Pair each skipped vertex with its orthogonal projection. Monotone
// parameters give a continuous traversal of the chord. Linear interpolation
// then bounds displacement between vertices by the larger endpoint error.
fn fits(points: &[XY], limit: f64) -> bool {
    let [x, y] = points[0];
    let [u, v] = points[points.len() - 1];
    let (dx, dy) = (u - x, v - y);
    let d2 = dx * dx + dy * dy;
    if !(d2 > 0. && d2.is_finite()) {
        return false;
    }
    let mut prev = 0.;
    for &[a, b] in &points[1..points.len() - 1] {
        let t = ((a - x) * dx + (b - y) * dy) / d2;
        if !((prev..=1.).contains(&t)
            && chipwise_trig::hypot(a - x - t * dx, b - y - t * dy) <= limit)
        {
            return false;
        }
        prev = t;
    }
    true
}

// Shortest subsequence in chord count. The original edges are already
// certified inside the region. No shortcut crosses a pass or turn boundary.
fn compact<const N: usize>(region: &Region2, p: &[XY; N], limit: f64) -> [bool; N] {
    let mut cost = [0; N];
    let mut prev = [0; N];
    for end in 2..N - 1 {
        cost[end] = cost[end - 1] + 1;
        prev[end] = end - 1;
        for begin in 1..end - 1 {
            if cost[begin] + 1 < cost[end]
                && fits(&p[begin..=end], limit)
                && inside(region, p[begin], p[end])
            {
                cost[end] = cost[begin] + 1;
                prev[end] = begin;
            }
        }
    }
    let mut keep = [false; N];
    keep[0] = true;
    keep[N - 1] = true;
    let mut i = N - 2;
    while i > 0 {
        keep[i] = true;
        i = prev[i];
    }
    keep
}

#[cfg(test)]
mod compact_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_preserve_progress_and_bound_interior_displacement() {
        let a = [0., 0.];
        let b = [1., 0.];
        assert!(fits(&[a, [0.5, 0.125], b], 0.125));
        assert!(!fits(&[a, [0.5, 0.125], b], 0.125_f64.next_down()));
        assert!(!fits(&[a, [0.8, 0.], [0.2, 0.], b], 1.));
        assert!(!fits(&[a, [1.1, 0.], b], 1.));
        assert!(!fits(&[a, b, a], 2.));
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> chipwise_geom::Contour2 {
        Region2::rectangle(Point2::new(x, y), Point2::new(x + w, y + h))
            .unwrap()
            .components()[0]
            .outer
            .clone()
    }

    #[test]
    fn turn_cannot_bridge_an_unsampled_void() {
        let outer = rect(0., 0., 4., 3.);
        let plain = Region2::from_contours(vec![outer.clone()], 1e-8).unwrap();
        let turns = zigzag(&plain, 1., 0., true, 4).unwrap();
        assert_eq!(turns.len(), 1);
        let a = turns[0][7];
        let b = turns[0][8];
        let mid: XY = std::array::from_fn(|i| 0.5 * (a[i] + b[i]));
        let hole = rect(mid[0] - 0.002, mid[1] - 0.002, 0.004, 0.004);
        let region = Region2::from_contours(vec![outer, hole], 1e-8).unwrap();
        assert!(
            turns[0]
                .iter()
                .all(|&p| region.signed_clearance(Point2::from_array(p)) >= 0.)
        );
        assert!(!inside(&region, a, b));
        let rows = zigzag(&region, 1., 0., false, 4).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(zigzag(&region, 1., 0., true, 4).unwrap(), rows);
    }

    #[test]
    fn islands_keep_independent_rows_and_a_shared_budget() {
        let region =
            Region2::from_contours(vec![rect(0., 0., 4., 3.), rect(6., 1., 3., 3.)], 1e-8).unwrap();
        let paths = zigzag(&region, 1., 0., true, 8).unwrap();
        assert_eq!(paths.len(), 2);
        assert!(
            paths
                .iter()
                .all(|p| p.iter().all(|q| (q[0] < 5.) == (p[0][0] < 5.)))
        );
        assert_eq!(zigzag(&region, 1., 0., true, 7), Err(Refusal::RasterLimit));
        assert_eq!(
            zigzag(&region, 1e-300, 0., true, 8),
            Err(Refusal::RasterLimit)
        );
        assert_eq!(
            zigzag(&region, f64::NAN, 0., true, 8),
            Err(Refusal::InvalidSpacing)
        );
        let circle = Region2::circle(Point2::ZERO, 1.).unwrap();
        assert_eq!(zigzag(&circle, 0.1, 0., true, 100), Err(Refusal::CurvedRim));
    }

    #[test]
    fn imported_sections_preserve_bore_and_split_slot() {
        use crate::strategy::boundary::{Permissions, connect};
        use chipwise_geom::{
            Bvh, Point3, Rigid, Unit3,
            plane2d::{SectionOptions, section_region},
        };
        let plate = include_bytes!("../../../../../cam/fixtures/coupons/drilled-plate.step");
        let slot = include_bytes!("../../../../../cam/fixtures/coupons/split-slot.step");
        for (bytes, z, components, area) in [
            (&plate[..], 4.3, 1, 1200. - std::f64::consts::PI * 2.5 * 2.5),
            (&slot[..], 12.3, 2, 560.),
        ] {
            let part = crate::Part::from_step_with_mesh_limit(bytes, 0.005).unwrap();
            let mesh = chipwise_cam::engine::environment::part_mesh(part.inner()).unwrap();
            let chart =
                Rigid::from_axes(Point3::new(0., 0., z), Unit3::X, Unit3::Y, 1e-12).unwrap();
            let region = section_region(
                &Bvh::new(&mesh),
                &chart,
                SectionOptions {
                    weld_tolerance_mm: 1e-7,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(region.components().len(), components);
            assert!((region.area() - area).abs() < 0.1);
            let mut rims = vec![];
            for component in region.components() {
                for rim in std::iter::once(&component.outer).chain(&component.holes) {
                    let mut points: Vec<_> =
                        rim.segments().iter().map(|s| s.from().to_array()).collect();
                    points.push(points[0]);
                    rims.push(points);
                }
            }
            for angle in [0., 0.31] {
                let paths = zigzag(&region, 1.44, angle, true, 1000).unwrap();
                let connected = connect(
                    &paths,
                    &rims,
                    Permissions {
                        reverse_passes: true,
                        recut_rims: true,
                    },
                )
                .unwrap();
                assert_eq!(connected.len(), components);
                for path in paths.iter().chain(&connected) {
                    for w in path.windows(2) {
                        let a = Point2::from_array(w[0]);
                        let b = Point2::from_array(w[1]);
                        if components == 1 {
                            // Exact circular bore, less the mesh deflection allowance.
                            let d = b - a;
                            let t = (-a.dot(d) / d.length_squared()).clamp(0., 1.);
                            assert!((a + t * d).length() >= 2.495 - 1e-8);
                        } else {
                            assert!(a.y.min(b.y) >= 5. - 1e-8 || a.y.max(b.y) <= -5. + 1e-8);
                        }
                    }
                }
            }
        }
    }
}
