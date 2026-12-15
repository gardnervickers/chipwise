//! A guided front is straight where it can sweep the whole edge from air
//! to air. Prove that case on the level polygons before marching the rest.
//! All passes and proposed links still go through the ordinary motion judge.

use super::*;
use chipwise_adaptive::{Input, Kind, Motion};

/// Stay inside the centre domain even after projection and grid rounding.
const GUARD: f64 = 2.0 * SAG;

/// X points out of the stock. Increasing Y cuts with material on the right.
struct Frame {
    normal: Point,
}

impl Frame {
    fn x(&self, [x, y]: Point) -> f64 {
        let [a, b] = self.normal;
        a * x + b * y
    }

    fn y(&self, [x, y]: Point) -> f64 {
        let [a, b] = self.normal;
        b * x - a * y
    }

    fn point(&self, x: f64, y: f64) -> Point {
        let [a, b] = self.normal;
        [a * x + b * y, b * x - a * y]
    }

    fn rect(&self, lo: f64, hi: f64, start: f64, end: f64) -> Paths64 {
        vec![ring(&[
            self.point(lo, start),
            self.point(hi, start),
            self.point(hi, end),
            self.point(lo, end),
        ])]
    }
}

struct Strip {
    frame: Frame,
    start: f64,
    end: f64,
    outside: f64,
    inside: f64,
    count: usize,
    clearance: f64,
}

impl Strip {
    fn fit(input: &Input, domain: &Paths64, stock: &Paths64, part: &Paths64) -> Option<Self> {
        // Simplification only proposes directions. Check the full polygons
        // below. Both sides of a rectangle may be equally long but only one
        // open, so try the broadest available support first.
        let [outer] = part.as_slice() else {
            return None;
        };
        let simple = clipper2_rust::simplify_path(outer, SAG * GRID, true);
        let mut edges: Vec<_> = simple
            .iter()
            .zip(simple.iter().cycle().skip(1))
            .filter_map(|(&a, &b)| {
                let (a, b) = (mm(a), mm(b));
                let length = (b[0] - a[0]).hypot(b[1] - a[1]);
                (length > 2.0 * input.radius).then_some((a, b, length))
            })
            .collect();
        edges.sort_by(|a, b| b.2.total_cmp(&a.2));
        edges
            .into_iter()
            .find_map(|edge| Self::along(input, domain, stock, part, edge))
    }

    fn along(
        input: &Input,
        domain: &Paths64,
        stock: &Paths64,
        part: &Paths64,
        (a, b, length): (Point, Point, f64),
    ) -> Option<Self> {
        let outer = &part[0];
        let r = input.radius;
        let f = Frame {
            normal: [(b[1] - a[1]) / length, (a[0] - b[0]) / length],
        };
        let bounds = |project: fn(&Frame, Point) -> f64| {
            outer
                .iter()
                .map(|&p| project(&f, mm(p)))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                    (lo.min(t), hi.max(t))
                })
        };
        let (back, front) = bounds(Frame::x);
        let (lo, hi) = bounds(Frame::y);
        if front - f.x(a) > SAG || length + 2. * r < hi - lo {
            return None;
        }

        // Project the *whole* forbidden set between the two air landings.
        // The outermost obstruction limits every stroke, even if only one
        // interior point of one stroke would have hit it.
        let clearance = input.link_clearance?;
        let air = r + clearance + GUARD;
        let (start, end) = (lo - air, hi + air);
        let travel = front + air;
        let need = f.rect(back, travel, start - GUARD, end + GUARD);
        let blocked = difference_64(&need, domain, FillRule::NonZero);
        let inside = blocked
            .iter()
            .flatten()
            .map(|&p| f.x(mm(p)) + GUARD)
            .fold(back + r, f64::max);
        let outside = front + r;
        let depth = outside - inside;
        let minimum = input
            .min_clearing_width?
            .max(input.trochoid_width.unwrap_or(0.));
        if depth < chipwise_adaptive::min_strip_room(r, minimum) {
            return None;
        }

        // Require productive passes across the interior and isolation
        // from every other patch, including during the return through air.
        let core = f.rect(inside - r + GUARD, front - GUARD, lo + r, hi - r);
        if !difference_64(&core, part, FillRule::NonZero).is_empty() {
            return None;
        }
        let envelope = f.rect(inside - air, travel + air, start - air, end + air);
        let nearby = intersect_64(&envelope, stock, FillRule::NonZero);
        if !difference_64(&nearby, part, FillRule::NonZero).is_empty() {
            return None;
        }

        let count = (depth / input.width_of_cut).ceil() as usize;
        Some(Self {
            frame: f,
            start,
            end,
            outside,
            inside,
            count,
            clearance,
        })
    }

    /// The first uncut half-plane starts at outside - radius. Every
    /// stroke advances it by at most the permitted radial engagement.
    /// Their union covers a rectangle exactly up to the last tangent.
    /// The return stands off the *preceding* cut on the cleared side.
    fn emit(
        self,
        input: &Input,
        motions: &mut Vec<Motion>,
        mut in_air: Option<&dyn Fn(Point, Point) -> bool>,
    ) -> Paths64 {
        let Self {
            frame,
            start,
            end,
            outside,
            inside,
            count,
            clearance,
        } = self;
        let step = (outside - inside) / count as f64;
        let mut previous = outside;
        let mut from_wall = false;
        for i in 1..=count {
            let regular = outside - i as f64 * step;
            let aligned = inside + (count - i) as f64 * input.width_of_cut;
            // The first live row can graze a boundary a prior level cut.
            // Working back from the wall at the maximum permitted pitch
            // gives the outermost row that still reaches the wall in the
            // remaining steps. Change spacing only if that row is empty.
            // The previous row stays fixed, so the transition is shorter.
            if let Some(clear) = in_air
                && !clear(frame.point(regular, start), frame.point(regular, end))
            {
                in_air = None;
                from_wall = regular < aligned
                    && aligned < previous
                    && clear(frame.point(aligned, start), frame.point(aligned, end));
            }
            let x = if from_wall { aligned } else { regular };
            let enter = frame.point(x, start);
            if i > 1 {
                let clear = previous + clearance;
                motions.push(Motion {
                    plain: None,
                    kind: Kind::Link,
                    points: vec![
                        frame.point(previous, end),
                        frame.point(clear, end),
                        frame.point(clear, start),
                        enter,
                    ],
                });
            }
            motions.push(Motion {
                plain: None,
                kind: Kind::Cut,
                points: vec![enter, frame.point(x, end)],
            });
            previous = x;
        }
        frame.rect(inside - input.radius, outside, start, end)
    }
}

pub(super) struct Band {
    reach: chipwise_geom::Aabb2,
    moves: Vec<Motion>,
}

/// Insert a straight band immediately before the first residual cut that
/// might reach that component. A false overlap can only move a band earlier.
/// This keeps its corner cleanup local even when another pocket shares its
/// level. A link is a proposal from a particular predecessor, so discard
/// it when that predecessor changes.
pub(super) fn schedule<'a>(bands: &'a [Band], rest: &'a [Motion]) -> Vec<&'a Motion> {
    let mut waiting: Vec<_> = bands.iter().collect();
    let mut result = Vec::new();
    // A descent belongs to the cut it opens. Resolve dependencies of the
    // entire stroke before emitting its first move, even if only the end
    // of the cut reaches a band.
    for stroke in rest.split_inclusive(|m| m.kind == Kind::Cut) {
        let before = result.len();
        for motion in stroke {
            if waiting.is_empty() {
                break;
            }
            if !matches!(motion.kind, Kind::Helix | Kind::Cut) {
                continue;
            }
            let span = chipwise_geom::Aabb2::from_points(
                motion
                    .points
                    .iter()
                    .copied()
                    .map(chipwise_geom::Point2::from),
            );
            waiting.retain(|band| {
                if !band.reach.intersects(&span) {
                    return true;
                }
                result.extend(&band.moves);
                false
            });
        }
        let changed = result.len() != before;
        // Travel from the previous stroke is obsolete after insertion.
        // Travel from a helix within this stroke still has its predecessor.
        result.extend(
            stroke
                .iter()
                .skip_while(|m| changed && matches!(m.kind, Kind::Link | Kind::Lift)),
        );
    }
    for band in waiting {
        result.extend(&band.moves)
    }
    result
}

/// Remove only the accounted bands from the input to the curved front.
/// The caller measures omissions against the original target and actual
/// sweeps, including the ends and any fragments beside a wall.
pub(super) fn peel(
    input: &mut Input,
    stock: &Paths64,
    domain: &Paths64,
    in_air: Option<&dyn Fn(Point, Point) -> bool>,
) -> Vec<Band> {
    if !(0.0 < input.width_of_cut && input.width_of_cut <= 2. * input.radius) {
        return Vec::new();
    }
    let mut bands = Vec::new();
    let mut cleared = Vec::new();
    let mut count = 0_usize;
    for part in pocket::components(stock) {
        if let Some(strip) = Strip::fit(input, domain, stock, &part) {
            count = count.saturating_add(strip.count);
            if count > chipwise_adaptive::MAX_PASSES {
                return Vec::new();
            }
            let reach = chipwise_geom::Aabb2::from_points(
                part[0].iter().map(|&p| chipwise_geom::Point2::from(mm(p))),
            )
            .expanded(input.radius + GUARD);
            let mut moves = Vec::new();
            cleared.extend(strip.emit(input, &mut moves, in_air));
            bands.push(Band { reach, moves });
        }
    }
    if !cleared.is_empty() {
        input.material = polylines(&difference_64(stock, &cleared, FillRule::NonZero));
    }
    bands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle(x: f64, y: f64, right: f64, top: f64) -> Vec<Point> {
        vec![[x, y], [right, y], [right, top], [x, top]]
    }

    fn blank() -> Input {
        Input {
            radius: 2.,
            width_of_cut: 0.72,
            cell: None,
            material: vec![rectangle(0., 0., 12., 35.)],
            domain: vec![rectangle(2., -6., 18., 41.)],
            min_clearing_width: Some(2.),
            link_clearance: Some(0.35),
            trochoid_width: Some(2.5),
        }
    }

    fn plan(input: &mut Input) -> Vec<Motion> {
        let domain = rings(&input.domain);
        let live = rings(&input.material);
        peel(input, &live, &domain, None)
            .into_iter()
            .flat_map(|b| b.moves)
            .collect()
    }

    #[test]
    fn a_return_can_align_to_the_wall_only_with_a_clear_transition() {
        // The third regular stroke is at 7.1. Reaching the wall at 4.2
        // with three more strokes of 1.1 puts it at most at 7.5.
        for normal in [[0.6, 0.8], [-1., 0.]] {
            let f = Frame { normal };
            let mut input = blank();
            input.width_of_cut = 1.1;
            let rows = |threshold: f64| {
                let strip = Strip {
                    frame: Frame { normal },
                    start: -11.,
                    end: 22.,
                    outside: 10.,
                    inside: 4.2,
                    count: 6,
                    clearance: 0.35,
                };
                let mut moves = Vec::new();
                strip.emit(
                    &input,
                    &mut moves,
                    Some(&|a, b| f.x(a).min(f.x(b)) > threshold),
                );
                for pair in moves.windows(2) {
                    assert_eq!(pair[0].points.last(), pair[1].points.first());
                }
                moves
                    .iter()
                    .filter(|m| m.kind == Kind::Cut)
                    .map(|m| f.x(m.points[0]))
                    .collect::<Vec<_>>()
            };
            let unchanged = rows(f64::INFINITY);
            assert!((unchanged[2] - 7.1).abs() < 1e-10);
            assert_eq!(rows(7.51), unchanged);
            let shifted = rows(7.35);
            assert_eq!(shifted[..2], unchanged[..2]);
            for (&x, wanted) in shifted[2..].iter().zip([7.5, 6.4, 5.3, 4.2]) {
                assert!((x - wanted).abs() < 1e-10);
            }
            assert!(
                shifted
                    .windows(2)
                    .all(|w| w[0] > w[1] && w[0] - w[1] <= 1.1 + 1e-10)
            );
        }
    }

    #[test]
    fn a_rotated_band_peels_from_its_open_side_with_bounded_contact_and_clear_returns() {
        for (c, s) in [(1., 0.), (0.6, 0.8), (-0.8, 0.6), (0., -1.)] {
            let mut input = blank();
            // Include a collinear split in the open side. The other side
            // has the same span but no room outside it for the return.
            input.material[0].insert(2, [12., 19.]);
            for p in input
                .material
                .iter_mut()
                .chain(input.domain.iter_mut())
                .flatten()
            {
                let [x, y] = *p;
                *p = [c * x - s * y + 34., s * x + c * y - 51.];
            }
            let motions = plan(&mut input);
            let local = |[x, y]: Point| {
                let (x, y) = (x - 34., y + 51.);
                [c * x + s * y, -s * x + c * y]
            };
            let mut wall = 12.;
            let mut tail = None;
            assert_eq!(motions.len(), 33);
            for (i, motion) in motions.iter().enumerate() {
                if let Some(last) = tail {
                    assert_eq!(motion.points[0], last)
                }
                tail = motion.points.last().copied();
                let points: Vec<_> = motion.points.iter().copied().map(local).collect();
                if i % 2 == 0 {
                    assert_eq!(motion.kind, Kind::Cut);
                    let [a, b]: [Point; 2] = points.try_into().unwrap();
                    assert!(a[1] > 37. && b[1] < -2.);
                    assert!((a[0] - b[0]).abs() < 1e-8);
                    let next = a[0] - 2.;
                    assert!(next >= 0. && (0.0..=0.720001).contains(&(wall - next)));
                    wall = next;
                } else {
                    assert_eq!(motion.kind, Kind::Link);
                    for leg in points.windows(2) {
                        let [a, b] = [leg[0], leg[1]];
                        assert!(
                            a[1].min(b[1]) > 37.
                                || a[1].max(b[1]) < -2.
                                || a[0].min(b[0]) > wall + 2.34
                        )
                    }
                }
            }
            assert!(wall <= GUARD + 1e-6);
            assert!((area_paths(&rings(&input.material)) / GRID.powi(2) - 35. * wall).abs() < 1e-4);
        }
    }

    #[test]
    fn an_interior_stop_limits_all_strokes_and_preserves_the_remainder() {
        let mut input = blank();
        let mut stop = rectangle(4., 12.5, 7., 12.55);
        stop.reverse();
        input.domain.push(stop);
        let paths = plan(&mut input);
        assert!(!paths.is_empty());
        assert!(paths.iter().flat_map(|m| &m.points).all(|p| p[0] > 7.));
        assert!(area_paths(&rings(&input.material)) / GRID.powi(2) >= 5. * 35.);
    }

    #[test]
    fn an_adjacent_feature_cannot_be_cut_on_a_return() {
        let mut input = blank();
        let neighbour = rectangle(12.01, 14., 12.5, 17.);
        input.material.push(neighbour.clone());
        let target = input.material.clone();
        assert!(plan(&mut input).is_empty());
        assert_eq!(input.material, target);

        input.material[1] = rectangle(-27., 10., -26., 11.);
        assert!(!plan(&mut input).is_empty());
        assert!(
            input
                .material
                .iter()
                .any(|ring| ring.contains(&[-27., 10.]))
        );
    }

    #[test]
    fn a_separate_pocket_stays_together_and_its_obsolete_exit_is_dropped() {
        let mut input = blank();
        let domain = rings(&input.domain);
        let live = rings(&input.material);
        let bands = peel(&mut input, &live, &domain, None);
        assert_eq!(bands.len(), 1);
        let lines = [
            Motion {
                plain: None,
                kind: Kind::Cut,
                points: vec![[21., -2.], [26., -2.]],
            },
            Motion {
                plain: None,
                kind: Kind::Link,
                points: vec![[26., -2.], [26., -4.]],
            },
            Motion {
                plain: None,
                kind: Kind::Cut,
                points: vec![[26., -4.], [21., -4.]],
            },
            Motion {
                plain: None,
                kind: Kind::Link,
                points: vec![[21., -4.], [18., 20.]],
            },
            // Both ends are outside the component. Its middle depends
            // on the straight cuts, so the band must already be complete.
            Motion {
                plain: None,
                kind: Kind::Cut,
                points: vec![[18., 20.], [-4., 20.]],
            },
        ];
        let ordered = schedule(&bands, &lines);
        assert_eq!(ordered.len(), 4 + bands[0].moves.len());
        for (actual, expected) in ordered.iter().zip(lines.iter().take(3)) {
            assert!(std::ptr::eq(*actual, expected));
        }
        assert!(std::ptr::eq(ordered[3], &bands[0].moves[0]));
        assert!(std::ptr::eq(*ordered.last().unwrap(), &lines[4]));
    }

    #[test]
    fn a_band_needed_by_the_first_cut_cannot_separate_it_from_its_entry() {
        let mut input = blank();
        let domain = rings(&input.domain);
        let live = rings(&input.material);
        let bands = peel(&mut input, &live, &domain, None);
        // The orbit misses the ledge. The first cut runs onto it. Preserve
        // both a direct start and a proposed travel from the orbit.
        for start in [20., 18.] {
            let mut rest = vec![Motion {
                plain: None,
                kind: Kind::Helix,
                points: vec![[20., 10.], [19., 11.], [18., 10.], [19., 9.], [20., 10.]],
            }];
            if start != 20. {
                rest.push(Motion {
                    plain: None,
                    kind: Kind::Link,
                    points: vec![[20., 10.], [start, 10.]],
                });
            }
            rest.push(Motion {
                plain: None,
                kind: Kind::Cut,
                points: vec![[start, 10.], [4., 10.]],
            });
            let ordered = schedule(&bands, &rest);
            let expected = bands[0].moves.iter().chain(&rest);
            assert_eq!(ordered.len(), bands[0].moves.len() + rest.len());
            for (actual, wanted) in ordered.into_iter().zip(expected) {
                assert!(std::ptr::eq(actual, wanted));
            }
        }
    }

    #[test]
    fn keep_bounded_and_interrupted_fronts_for_the_general_planner() {
        let mut closed = blank();
        closed.domain = vec![rectangle(2., 2., 10., 33.)];
        let mut split = blank();
        split.material[0].splice(2..2, [[12., 14.], [6., 14.], [6., 16.], [12., 16.]]);
        let mut narrow = blank();
        narrow.domain = vec![rectangle(11.5, -5., 20., 40.)];
        for mut input in [closed, split, narrow] {
            let target = input.material.clone();
            assert!(plan(&mut input).is_empty());
            assert_eq!(input.material, target);
        }
    }
}
