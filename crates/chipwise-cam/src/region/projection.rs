//! Linearize a placed trim for a machining limit. A sagitta at one or
//! several interior stations cannot bound a spline between those stations.
use chipwise_geom::{
    Point3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_ops_rotary::wrapped::WrapFrame;
use haecceity::{brep::Edge, geom::Curve, nurbs::NurbsCurve, sampling::edge_interval};

const UNRESOLVED: &str = "Cannot bound the selected STEP trim within machining tolerance.";
const MAX_POINTS: usize = 65536;

#[derive(Clone, Copy)]
pub(crate) struct Projection<'a> {
    frame: Option<&'a WrapFrame>,
    pub(super) mm: f64,
}

impl<'a> Projection<'a> {
    pub fn new(frame: Option<&'a WrapFrame>, finish_mm: f64) -> Result<Self, String> {
        let budget = ToleranceBudget::finishing()
            .scaled_to(finish_mm)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            frame,
            mm: budget
                .share(ToleranceStage::Tessellation)
                .min(haecceity::sampling::CHORD_TOLERANCE),
        })
    }

    // Match each positive rational Bezier pole to a nondecreasing
    // station of the chord. Using the same rational basis there gives
    // a continuous traversal of that chord, in order, within max(error).
    // This includes endpoint snaps and survives any orthogonal projection.
    fn fits(self, poles: &[Pole], a: Point3, b: Point3) -> bool {
        let chord = b - a;
        let mut station: f64 = 0.;
        let mut error: f64 = 0.;
        for (i, &pole) in poles.iter().enumerate() {
            let p = pole.point();
            if i + 1 == poles.len() {
                station = 1.;
            } else if i > 0 && chord.length_squared() > 0. {
                station = station.max(((p - a).dot(chord) / chord.length_squared()).min(1.));
            }
            error = error.max(p.distance(a + station * chord));
        }
        let Some(frame) = self.frame else {
            return error <= self.mm;
        };
        // All poles and both snapped vertices in one open radial half
        // plane prove the lift, even across the cut. On their hull, r>=h.
        // The cylindrical chart is max(1,R/h)-Lipschitz there. Along the
        // physical chord the angular Hessian has norm <= 1/h², so linear
        // interpolation in the chart costs at most R |radial chord|²/8h².
        let axis = frame.axis().get();
        let radial = |v: Point3| v - axis * axis.dot(v);
        let Some(dir) = radial(a - frame.origin()).try_normalize() else {
            return false;
        };
        let h = poles
            .iter()
            .map(|p| p.point())
            .chain([a, b])
            .map(|p| (p - frame.origin()).dot(dir))
            .fold(f64::INFINITY, f64::min);
        let r = frame.radius();
        h > 0.
            && (r / h).max(1.) * error + r * radial(chord).length_squared() / (8. * h * h)
                <= self.mm
    }

    fn refine(
        self,
        mut poles: Vec<Pole>,
        b: Point3,
        depth: usize,
        out: &mut Vec<Point3>,
    ) -> Result<(), String> {
        let a = *out.last().ok_or(UNRESOLVED)?;
        if depth > 28
            || out.len() >= MAX_POINTS
            || !a.is_finite()
            || !b.is_finite()
            || poles
                .iter()
                .any(|p| !(p.w > 0. && p.w.is_finite() && p.point().is_finite()))
        {
            return Err(UNRESOLVED.into());
        }
        if self.fits(&poles, a, b) {
            out.push(b);
            return Ok(());
        }
        // de Casteljau in homogeneous coordinates.
        let n = poles.len();
        let mut left = Vec::with_capacity(n);
        left.push(poles[0]);
        for k in (1..n).rev() {
            for j in 0..k {
                poles[j] = poles[j].mix(poles[j + 1], 0.5);
            }
            left.push(poles[0]);
        }
        self.refine(left, poles[0].point(), depth + 1, out)?;
        self.refine(poles, b, depth + 1, out)
    }

    pub fn append(self, edge: &Edge, forward: bool, out: &mut Vec<Point3>) -> Result<(), String> {
        let (start, end) = if forward {
            (edge.start, edge.end)
        } else {
            (edge.end, edge.start)
        };
        let start = Point3::from_array(start);
        if out.is_empty() {
            out.push(start);
        }
        if out.last() != Some(&start) {
            return Err("The placed chain is discontinuous.".into());
        }
        let mut pieces = spans(edge, forward)?.into_iter().peekable();
        while let Some(poles) = pieces.next() {
            let b = if pieces.peek().is_some() {
                poles.last().ok_or(UNRESOLVED)?.point()
            } else {
                Point3::from_array(end)
            };
            self.refine(poles, b, 0, out)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Pole {
    xyz: Point3,
    w: f64,
}

impl Pole {
    fn new(p: [f64; 3], w: f64) -> Self {
        Self {
            xyz: Point3::from_array(p) * w,
            w,
        }
    }
    fn point(self) -> Point3 {
        self.xyz / self.w
    }
    fn mix(self, other: Self, t: f64) -> Self {
        Self {
            xyz: self.xyz * (1. - t) + other.xyz * t,
            w: self.w * (1. - t) + other.w * t,
        }
    }
}

// Polar de Boor evaluation on a single nonempty knot span. The j-th
// Bernstein coefficient on [a,b] is the blossom at (a^(p-j),b^j).
fn bezier(n: &NurbsCurve, i: usize, a: f64, b: f64) -> Result<Vec<Pole>, String> {
    let u = n.knots();
    let p = n.degree();
    let mut result = Vec::with_capacity(p + 1);
    for j in 0..=p {
        let mut d: Vec<_> = (i - p..=i)
            .map(|k| Pole::new(n.control_points()[k], n.weights()[k]))
            .collect();
        for r in 1..=p {
            let t = if r <= p - j { a } else { b };
            for k in (r..=p).rev() {
                let h = i - p + k;
                let alpha = (t - u[h]) / (u[h + p + 1 - r] - u[h]);
                if !(0. ..=1.).contains(&alpha) {
                    return Err(UNRESOLVED.into());
                }
                d[k] = d[k - 1].mix(d[k], alpha);
            }
        }
        result.push(d[p]);
    }
    Ok(result)
}

fn spans(edge: &Edge, forward: bool) -> Result<Vec<Vec<Pole>>, String> {
    let one = |p| Pole::new(p, 1.);
    if let Curve::Line { .. } = edge.curve {
        let (a, b) = if forward {
            (edge.start, edge.end)
        } else {
            (edge.end, edge.start)
        };
        return Ok(vec![vec![one(a), one(b)]]);
    }
    let (mut a, mut b) = edge_interval(
        &edge.curve,
        edge.start,
        edge.end,
        edge.same_sense,
        edge.is_closed(),
    );
    if !forward {
        std::mem::swap(&mut a, &mut b);
    }
    if !a.is_finite() || !b.is_finite() || a == b {
        return Err(UNRESOLVED.into());
    }
    let mut pieces = Vec::new();
    match &edge.curve {
        Curve::Nurbs(n) => {
            let (lo, hi) = n.domain();
            if !(1..=32).contains(&n.degree()) || n.control_points().len() > MAX_POINTS || hi <= lo
            {
                return Err(UNRESOLVED.into());
            }
            // The edge can cross the seam once, in either sense.
            for turn in -1..=1 {
                if turn != 0 && !n.is_closed() {
                    continue;
                }
                let shift = turn as f64 * (hi - lo);
                for i in n.degree()..n.control_points().len() {
                    let x = n.knots()[i].max(a.min(b) - shift);
                    let y = n.knots()[i + 1].min(a.max(b) - shift);
                    if y > x {
                        pieces.push(bezier(n, i, x, y)?);
                    }
                }
            }
            if b < a {
                pieces.reverse();
                for poles in &mut pieces {
                    poles.reverse();
                }
            }
        }
        Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. } => {
            // Rational quadratic arcs of at most a quarter turn.
            let count = ((b - a).abs() / std::f64::consts::FRAC_PI_2).ceil() as usize;
            let center = Point3::from_array(frame.origin);
            for i in 0..count {
                let x = a + (b - a) * i as f64 / count as f64;
                let y = a + (b - a) * (i + 1) as f64 / count as f64;
                let w = chipwise_trig::cos((y - x) * 0.5);
                let mid = Point3::from_array(edge.curve.value((x + y) * 0.5));
                pieces.push(vec![
                    one(edge.curve.value(x)),
                    Pole {
                        xyz: mid - center * (1. - w),
                        w,
                    },
                    one(edge.curve.value(y)),
                ]);
            }
        }
        Curve::Line { .. } => unreachable!(),
    }
    if pieces.is_empty() {
        return Err(UNRESOLVED.into());
    }
    Ok(pieces)
}

/// One-sided outward tangents for an open machining boundary. A secant
/// error, however small locally, can move a distant stock return arbitrarily.
pub(super) fn outward(edge: &Edge, forward: bool) -> Result<Point3, String> {
    let pieces = spans(edge, forward)?;
    let poles = &pieces[0];
    (poles[0].point() - poles[1].point())
        .try_normalize()
        .ok_or_else(|| "Cannot determine the tangent of the selected STEP trim.".into())
}

/// An infinite limit requires an actual straight support, including
/// between all sample stations. Its placed vertices set the direction.
pub(super) fn straight(edge: &Edge) -> Result<[Point3; 2], String> {
    let a = Point3::from_array(edge.start);
    let b = Point3::from_array(edge.end);
    let invalid = "A picked limit requires a straight edge.";
    let axis = (b - a).try_normalize().ok_or(invalid)?;
    if !matches!(edge.curve, Curve::Line { .. })
        && spans(edge, true)?.iter().flatten().any(|p| {
            let deviation = (p.point() - a).cross(axis).length();
            !deviation.is_finite() || deviation > 1e-9
        })
    {
        return Err(invalid.into());
    }
    Ok([a, b])
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::Unit3;

    fn edge(curve: Curve, a: f64, b: f64) -> Edge {
        let (start, end) = (curve.value(a), curve.value(b));
        Edge {
            start,
            end,
            curve,
            vertices: (0, 1),
            same_sense: true,
            samples: vec![start, end],
        }
    }

    fn path(edge: &Edge, projection: Projection<'_>) -> Vec<Point3> {
        let mut out = Vec::new();
        projection.append(edge, true, &mut out).unwrap();
        out
    }

    fn distance(points: &[Point3], p: Point3) -> f64 {
        points
            .windows(2)
            .map(|w| {
                let v = w[1] - w[0];
                p.distance(w[0] + v * ((p - w[0]).dot(v) / v.length_squared()).clamp(0., 1.))
            })
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn changing_only_knot_positions_cannot_hide_an_inward_notch() {
        let poles = vec![
            [4., 4., 0.],
            [16.064, 4., 0.],
            [16.48, 12., 0.],
            [16.896, 4., 0.],
            [36., 4., 0.],
        ];
        for [a, b, c] in [[0.377, 0.390, 0.403], [0.375, 0.5, 0.625]] {
            let n = NurbsCurve::new(1, poles.clone(), vec![1.; 5], vec![0., 0., a, b, c, 1., 1.])
                .unwrap();
            let edge = edge(Curve::Nurbs(n), 0., 1.);
            let imported =
                haecceity::sampling::sample_edge(&edge.curve, edge.start, edge.end, true, false);
            assert_eq!(imported.iter().any(|p| p[1] > 10.), b == 0.5);
            let points = path(&edge, Projection::new(None, 0.01).unwrap());
            assert_eq!(
                points,
                poles
                    .iter()
                    .copied()
                    .map(Point3::from_array)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn rational_reverse_curvature_trim_and_split_preserve_both_lobes() {
        // A rational cubic with opposite lobes has exactly zero midpoint
        // sagitta. Check against the explicit rational polynomial.
        let n = NurbsCurve::new(
            3,
            vec![[0., 0., 5.], [1., 4., 5.], [3., -4., 5.], [4., 0., 5.]],
            vec![1., 2., 2., 1.],
            vec![0., 0., 0., 0., 1., 1., 1., 1.],
        )
        .unwrap();
        let curve = Curve::Nurbs(n);
        let oracle = |t: f64| {
            let u = 1. - t;
            let a = u * u * u;
            let b = 6. * u * u * t;
            let c = 6. * u * t * t;
            let d = t * t * t;
            Point3::new(
                (b + 3. * c + 4. * d) / (a + b + c + d),
                4. * (b - c) / (a + b + c + d),
                5.,
            )
        };
        assert_eq!(oracle(0.5), Point3::new(2., 0., 5.));
        let p = Projection::new(None, 0.0001).unwrap();
        let whole = edge(curve.clone(), 0.08, 0.92);
        let direct = path(&whole, p);
        let mut split = path(&edge(curve.clone(), 0.08, 0.39), p);
        p.append(&edge(curve, 0.39, 0.92), true, &mut split)
            .unwrap();
        let mut reverse = Vec::new();
        p.append(&whole, false, &mut reverse).unwrap();
        for t in 80..=920 {
            let point = oracle(t as f64 / 1000.);
            for points in [&direct, &split, &reverse] {
                assert!(distance(points, point) <= p.mm);
            }
        }
        assert!(direct.len() > path(&whole, Projection::new(None, 0.01).unwrap()).len());
    }

    #[test]
    fn near_axis_chord_is_bounded_in_the_developed_chart_and_crossing_refuses() {
        // A perfect physical straight line is curved in the chart.
        let frame = WrapFrame::on_cylinder(Point3::ZERO, Unit3::X, 10., Unit3::Z).unwrap();
        let p = Projection::new(Some(&frame), 0.01).unwrap();
        let e = edge(
            Curve::Line {
                origin: [0., -1., 0.125],
                dir: [1., 2., 0.],
            },
            0.,
            1.,
        );
        let chart = |q: Point3| Point3::new(q.x, 10. * chipwise_trig::atan2(q.y, q.z), 0.);
        let points = path(&e, p).into_iter().map(chart).collect::<Vec<_>>();
        assert!(points.len() > 2);
        for i in 0..=500 {
            let t = i as f64 / 500.;
            assert!(distance(&points, chart(Point3::new(t, 2. * t - 1., 0.125))) <= p.mm);
        }
        let e = edge(
            Curve::Line {
                origin: [0., -1., 0.],
                dir: [1., 2., 0.],
            },
            0.,
            1.,
        );
        assert!(p.append(&e, true, &mut Vec::new()).is_err());
    }

    #[test]
    fn oblique_conic_has_a_bound_and_true_end_tangents() {
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let frame = haecceity::geom::Frame {
            origin: [0.; 3],
            x: [1., 0., 0.],
            y: [0., c, c],
            z: [0., -c, c],
        };
        let e = edge(
            Curve::Ellipse {
                frame,
                major: 8.,
                minor: 2.,
            },
            0.,
            std::f64::consts::PI,
        );
        let p = Projection::new(None, 0.01).unwrap();
        let points = path(&e, p);
        for i in 0..=500 {
            let t = std::f64::consts::PI * i as f64 / 500.;
            assert!(distance(&points, Point3::from_array(e.curve.value(t))) <= p.mm);
        }
        let tangent = Point3::new(0., -c, -c);
        assert!(outward(&e, true).unwrap().distance(tangent) < 1e-10);
        assert!(outward(&e, false).unwrap().distance(tangent) < 1e-10);
        let mut unrelated = e;
        unrelated.end[0] += 0.1;
        assert!(p.append(&unrelated, true, &mut Vec::new()).is_err());
    }
}
