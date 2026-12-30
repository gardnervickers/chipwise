//! Parallel curves of a tangent chain. Every source segment must survive at
//! both nominal walls. Trimming a fold or joining over a gap would change the
//! requested slot, even if the resulting area looked machinable.
use super::{CHIP_STATION_SPACING_MM, CornerLeftover, Layer, MAX_LEVELS, Slot, SlotEnd};
use chipwise_geom::{
    Point2, Vec2,
    plane2d::{Contour2, Region2, Seg2},
};
use chipwise_toolpath::MoveKind;

pub(super) const EPS: f64 = 1e-6;
// An imported chain may have many splits, each repeated on every
// track, ramp traversal and axial level. Bound the expanded path too.
pub(super) const MAX_SEGMENTS: usize = 1_000_000;
const SIZE_ERROR: &str =
    "Too many slot moves. Simplify the guide, increase stepdown or split the operation.";
const PAIR_ERROR: &str = "Pick matching rims at constant normal spacing with corresponding ends. For changing width, use area clearing.";
const OFFSET_ERROR: &str =
    "The slot walls fold or cross. Reduce the width or increase the bend radius and spacing.";

fn tangent(s: Seg2, t: f64) -> Vec2 {
    // Contour2 rejects degenerate segments on construction.
    s.tangent_at(t).expect("valid segment").get()
}

fn parallel(source: &Contour2, left: f64) -> Result<Contour2, &'static str> {
    let mut result = Vec::with_capacity(source.segments().len());
    for &s in source.segments() {
        let from = s.from() + tangent(s, 0.).perp() * left;
        let to = s.to() + tangent(s, 1.).perp() * left;
        result.push(match s {
            Seg2::Line { .. } => Seg2::Line { from, to },
            Seg2::Arc { center, ccw, .. } => {
                let inward = if ccw { left } else { -left };
                if s.from().distance(center) - inward <= EPS {
                    return Err(OFFSET_ERROR);
                }
                Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw,
                }
            }
        });
    }
    Contour2::new(result,source.is_closed(),EPS)
        .map_err(|_| "Use tangent lines and circular arcs throughout the slot, including the seam. Round sharp bends first.")
}

// Compare ordered runs of one supporting line or circle, merging any
// subdivision at STEP edge boundaries and through a closed chain's seam.
struct Run {
    first: Seg2,
    length: f64,
}

fn same_curve(a: Seg2, b: Seg2) -> bool {
    match (a, b) {
        (
            Seg2::Arc {
                center: x, ccw: u, ..
            },
            Seg2::Arc {
                center: y, ccw: v, ..
            },
        ) => {
            u == v
                && x.distance(y) < EPS
                && (a.from().distance(x) - b.from().distance(y)).abs() < EPS
        }
        (Seg2::Line { .. }, Seg2::Line { .. }) => {
            tangent(a, 0.).distance(tangent(b, 0.)) < EPS
                && [b.from(), b.to()]
                    .into_iter()
                    .all(|p| (p - a.from()).perp_dot(tangent(a, 0.)).abs() < EPS)
        }
        _ => false,
    }
}

fn runs(chain: &Contour2) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for &s in chain.segments() {
        if let Some(last) = runs.last_mut().filter(|r| same_curve(r.first, s)) {
            last.length += s.length();
        } else {
            runs.push(Run {
                first: s,
                length: s.length(),
            });
        }
    }
    if chain.is_closed() && runs.len() > 1 && same_curve(runs.last().unwrap().first, runs[0].first)
    {
        let last = runs.pop().unwrap();
        runs[0].first = last.first;
        runs[0].length += last.length;
    }
    runs
}

fn coincident(a: &Contour2, b: &Contour2) -> bool {
    let (aa, mut bb) = (runs(a), runs(b));
    if aa.len() != bb.len() {
        return false;
    }
    let circle = a.is_closed() && aa.len() == 1;
    if a.is_closed() && !circle {
        let Some(i) = bb
            .iter()
            .position(|r| r.first.from().distance(aa[0].first.from()) < EPS)
        else {
            return false;
        };
        bb.rotate_left(i);
    }
    aa.iter().zip(&bb).all(|(x, y)| {
        (circle || x.first.from().distance(y.first.from()) < EPS)
            && (x.length - y.length).abs() < EPS
            && same_curve(x.first, y.first)
    })
}

/// The first rim defines direction and seam. Recover the centre and width
/// only when the entire second rim equals its directed parallel, in either
/// traversal direction. No vertex correspondence or equal arc lengths assumed.
pub fn between_rims(a: &Contour2, b: &Contour2) -> Result<(Contour2, f64), &'static str> {
    if a.is_closed() != b.is_closed() {
        return Err(PAIR_ERROR);
    }
    let start = a.segments()[0];
    let across = tangent(start, 0.).perp();
    let left = (b.closest_point(start.from()) - start.from()).dot(across);
    if left.abs() <= EPS {
        return Err(PAIR_ERROR);
    }
    let wall = parallel(a, left)?;
    if !(coincident(&wall, b) || coincident(&wall, &b.reversed())) {
        return Err(PAIR_ERROR);
    }
    Ok((parallel(a, left / 2.)?, left.abs()))
}

fn endpoints(c: &Contour2) -> [Point2; 2] {
    [c.segments()[0].from(), c.segments().last().unwrap().to()]
}

fn outward(c: &Contour2) -> [Vec2; 2] {
    [
        -tangent(c.segments()[0], 0.),
        tangent(*c.segments().last().unwrap(), 1.),
    ]
}

/// Add straight runs at open mouths. Positive distances always point away
/// from the chain, regardless of the picked direction.
pub fn extend_mouths(c: &Contour2, extra: [f64; 2]) -> Result<Contour2, &'static str> {
    if extra == [0.; 2] {
        return Ok(c.clone());
    }
    if c.is_closed() {
        return Err("A closed channel has no mouths to extend.");
    }
    let [a, b] = endpoints(c);
    let [u, v] = outward(c);
    let mut parts = c.segments().to_vec();
    if extra[0] > 0. {
        parts.insert(
            0,
            Seg2::Line {
                from: a + u * extra[0],
                to: a,
            },
        );
    }
    if extra[1] > 0. {
        parts.push(Seg2::Line {
            from: b,
            to: b + v * extra[1],
        });
    }
    Contour2::new(parts, false, EPS).map_err(|_| OFFSET_ERROR)
}

fn validate_band(c: &Contour2, half: f64, ends: [SlotEnd; 2]) -> Result<(), &'static str> {
    let left = parallel(c, half)?;
    let right = parallel(c, -half)?;
    let rings = if c.is_closed() {
        vec![left, right]
    } else {
        let [a, b] = endpoints(c);
        let [l0, l1] = endpoints(&left);
        let [r0, r1] = endpoints(&right);
        let cap = |end, from, to, center| {
            if end == SlotEnd::Round {
                Seg2::Arc {
                    from,
                    to,
                    center,
                    ccw: true,
                }
            } else {
                Seg2::Line { from, to }
            }
        };
        let mut ring = right.segments().to_vec();
        ring.push(cap(ends[1], r1, l1, b));
        ring.extend(left.reversed().segments());
        ring.push(cap(ends[0], l0, r0, a));
        vec![Contour2::new(ring, true, EPS).map_err(|_| OFFSET_ERROR)?]
    };
    let band = Region2::from_contours(rings, EPS).map_err(|_| OFFSET_ERROR)?;
    if band.components().len() != 1
        || band.components()[0].holes.len() != usize::from(c.is_closed())
    {
        return Err(OFFSET_ERROR);
    }
    Ok(())
}

// A side circuit can begin at either cap. Finish the opening sweep at
// whichever end the ramp leaves free, then take the same climb circuit.
struct Circuit {
    segments: Vec<Seg2>,
    start_cap: usize,
}
pub(super) struct Channel {
    spine: Contour2,
    open: bool,
    tracks: Vec<Circuit>,
    leftovers: Vec<CornerLeftover>,
}

impl Channel {
    pub(super) fn mouths(c: &Contour2) -> [(Point2, Vec2); 2] {
        let points = endpoints(c);
        let axes = outward(c);
        [(points[0], axes[0]), (points[1], axes[1])]
    }

    pub(super) fn new(
        mut c: Contour2,
        slot: Slot,
        offsets: &[f64],
        radius: f64,
        allowance: f64,
        floor: f64,
    ) -> Result<Self, &'static str> {
        let half = slot.width / 2.;
        let mut ends = slot.ends;
        if c.is_closed() && ends != [SlotEnd::Round; 2] {
            return Err("Remove end treatments from a closed channel.");
        }
        if ends[1] == SlotEnd::Open && ends[0] != SlotEnd::Open {
            c = c.reversed();
            ends.reverse();
        }
        if c.segments().len().saturating_mul(2 * offsets.len() + 1) > MAX_SEGMENTS {
            return Err(SIZE_ERROR);
        }
        validate_band(&c, half, ends)?;
        let mut trim = [0.; 2];
        let mut leftovers = Vec::new();
        for (i, (at, axis)) in Self::mouths(&c).into_iter().enumerate() {
            if matches!(ends[i], SlotEnd::Filleted(_)) {
                return Err("Choose round, open or square for a channel end.");
            }
            if ends[i] != SlotEnd::Square {
                continue;
            }
            let run = if i == 0 { c.clone() } else { c.reversed() };
            let straight: f64 = run
                .segments()
                .iter()
                .take_while(|s| matches!(s, Seg2::Line { .. }))
                .map(|s| s.length())
                .sum();
            if straight < half {
                return Err(
                    "A square end needs a tangent straight run at least half the slot width. Extend the run or choose round.",
                );
            }
            trim[i] = half;
            for side in [-1., 1.] {
                leftovers.push(CornerLeftover {
                    at: (at - axis * allowance + axis.perp() * (half - allowance) * side)
                        .extend(floor),
                    radius_mm: radius,
                    remaining_mm: radius * (2f64.sqrt() - 1.),
                });
            }
        }
        let spine = c
            .sub_contour(trim[0], c.length() - trim[1], EPS)
            .map_err(|_| "The end treatments leave no room to ramp along this slot.")?;
        let mut tracks = Vec::new();
        for &offset in offsets {
            let mut layer = Layer::new(endpoints(&spine)[1], 0.);
            let left = parallel(&spine, offset)?.reversed();
            let right = parallel(&spine, -offset)?;
            let [a, b] = endpoints(&spine);
            let [u, v] = outward(&spine);
            let tip = |end, at: Point2, axis: Vec2| {
                if end == SlotEnd::Open {
                    at
                } else {
                    at + axis * offset
                }
            };
            let enter = |layer: &mut Layer, end, center: Point2, to, axis: Vec2| {
                if end == SlotEnd::Round {
                    layer.arc(to, center, 0.);
                } else {
                    layer.line(tip(end, to, axis), 0., MoveKind::Cut);
                    layer.line(to, 0., MoveKind::Cut);
                }
            };
            let exit = |layer: &mut Layer, end, center: Point2, axis: Vec2| {
                let to = tip(end, center, axis);
                if end == SlotEnd::Round {
                    layer.arc(to, center, 0.);
                } else {
                    layer.line(tip(end, layer.at, axis), 0., MoveKind::Cut);
                    layer.line(to, 0., MoveKind::Cut);
                }
            };
            let start_cap;
            if spine.is_closed() {
                start_cap = 0;
                layer.line(endpoints(&left)[0], 0., MoveKind::Cut);
                layer.follow(&left, 0., MoveKind::Cut);
                layer.line(endpoints(&right)[0], 0., MoveKind::Cut);
                layer.follow(&right, 0., MoveKind::Cut);
                layer.line(a, 0., MoveKind::Cut);
            } else {
                layer = Layer::new(tip(ends[1], b, v), 0.);
                enter(&mut layer, ends[1], b, endpoints(&left)[0], v);
                layer.follow(&left, 0., MoveKind::Cut);
                exit(&mut layer, ends[0], a, u);
                start_cap = layer.segments.len();
                enter(&mut layer, ends[0], a, endpoints(&right)[0], u);
                layer.follow(&right, 0., MoveKind::Cut);
                exit(&mut layer, ends[1], b, v);
            }
            tracks.push(Circuit {
                segments: layer.segments,
                start_cap,
            });
        }
        Ok(Self {
            spine,
            open: ends[0] == SlotEnd::Open,
            tracks,
            leftovers,
        })
    }

    pub(super) fn layer(
        &self,
        previous: f64,
        depth: f64,
        angle: f64,
        deep: bool,
        remaining: &mut usize,
    ) -> Result<Layer, &'static str> {
        let spine = &self.spine;
        let length = spine.length();
        let back = spine.reversed();
        let mut path = Layer::new(
            endpoints(spine)[0],
            if self.open { depth } else { previous },
        );
        let mut backstroke = false;
        if !self.open {
            if !(angle > 0. && angle < 90.) {
                return Err("Choose a ramp angle between 0 and 90 degrees.");
            }
            // Whole traversals keep the ramp on the guide and avoid a chord
            // back to the start. A loop ramps continuously in its picked direction.
            let n = ((previous - depth) / (length * chipwise_trig::tan(angle.to_radians())))
                .ceil()
                .max(1.) as usize;
            if n > MAX_LEVELS {
                return Err("The channel is too short for this ramp. Reduce the stepdown.");
            }
            if n.saturating_mul(spine.segments().len()) > *remaining {
                return Err(SIZE_ERROR);
            }
            for i in 1..=n {
                let z = depth + (previous - depth) * (n - i) as f64 / n as f64;
                path.follow(
                    if !spine.is_closed() && i % 2 == 0 {
                        &back
                    } else {
                        spine
                    },
                    z,
                    MoveKind::Ramp,
                );
            }
            backstroke = !spine.is_closed() && n % 2 == 1;
        }
        let opening = if backstroke { &back } else { spine };
        if deep {
            for s in opening.segments() {
                let n = (s.length() / CHIP_STATION_SPACING_MM).ceil() as usize;
                if n.saturating_add(path.segments.len()) > *remaining {
                    return Err(SIZE_ERROR);
                }
                for i in 0..n {
                    let piece = s
                        .subsegment(i as f64 / n as f64, (i + 1) as f64 / n as f64, EPS)
                        .map_err(|_| "Cannot place chip clearing stations on the slot guide.")?;
                    path.push(piece, depth, MoveKind::Cut);
                }
            }
        } else {
            path.follow(opening, depth, MoveKind::Cut);
        }
        // Each new circuit grows by at most the selected stepover. Stay
        // at the same cap between tracks, then withdraw on the centre.
        let anchor = path.at;
        for track in &self.tracks {
            let index = if backstroke { track.start_cap } else { 0 };
            let (before, after) = track.segments.split_at(index);
            path.line(after[0].from(), depth, MoveKind::Cut);
            for &s in after.iter().chain(before) {
                path.push(s, depth, MoveKind::Cut);
            }
        }
        path.line(anchor, depth, MoveKind::Cut);
        if self.open {
            path.follow(&back, depth, MoveKind::Cut);
        }
        *remaining = remaining
            .checked_sub(path.segments.len())
            .ok_or(SIZE_ERROR)?;
        Ok(path)
    }

    pub(super) fn open(&self) -> bool {
        self.open
    }
    pub(super) fn leftovers(self) -> Vec<CornerLeftover> {
        self.leftovers
    }
}

impl Layer {
    fn follow(&mut self, c: &Contour2, depth: f64, kind: MoveKind) {
        let z = *self.depths.last().unwrap();
        let length = c.length();
        let mut travel = 0.;
        for &s in c.segments() {
            travel += s.length();
            self.push(s, z + (depth - z) * (travel / length), kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(vertices: &[[f64; 3]], closed: bool) -> Contour2 {
        Contour2::from_bulges(vertices, closed, EPS).unwrap()
    }

    #[test]
    fn joined_line_and_arc_rims_allow_different_splits_and_directions() {
        // A race track. The first rim starts in a straight. The second
        // starts halfway around an end, has another split line and winds CW.
        let outer = curve(
            &[
                [0., -5., 0.],
                [8., -5., 1.],
                [8., 5., 0.],
                [-8., 5., 1.],
                [-8., -5., 0.],
            ],
            true,
        );
        let b = 2f64.sqrt() - 1.;
        let inner = curve(
            &[
                [11., 0., -b],
                [8., -3., 0.],
                [-8., -3., -1.],
                [-8., 3., 0.],
                [2., 3., 0.],
                [8., 3., -b],
            ],
            true,
        );
        let (axis, width) = between_rims(&outer, &inner).unwrap();
        assert!((width - 2.).abs() < EPS);
        assert!(axis.is_closed() && axis.is_ccw());
        assert!(axis.point_at(0.).distance(Point2::new(0., -4.)) < EPS);
        assert!((axis.length() - 32. - 8. * std::f64::consts::PI).abs() < EPS);
        validate_band(&axis, 1., [SlotEnd::Round; 2]).unwrap();
        let changed = curve(
            &[
                [11., 0., -b],
                [8., -3., 0.],
                [-8., -3., -1.],
                [-8., 3., 0.],
                [2., 3.1, 0.],
                [8., 3., -b],
            ],
            true,
        );
        assert!(between_rims(&outer, &changed).is_err());
    }

    #[test]
    fn a_square_wall_and_open_mouth_follow_different_tangents() {
        let b = 2f64.sqrt() - 1.;
        let source = curve(
            &[[-15., -8., 0.], [0., -8., b], [8., 0., 0.], [8., 13., 0.]],
            false,
        );
        let extended = extend_mouths(&source, [0., 4.]).unwrap();
        let slot = Slot {
            a: endpoints(&source)[0],
            b: endpoints(&source)[1],
            width: 6.,
            top: 0.,
            floor: -2.,
            ends: [SlotEnd::Square, SlotEnd::Open],
        };
        let channel = Channel::new(extended, slot, &[0.5, 1., 1.5], 1., 0.5, -2.).unwrap();
        let mut budget = MAX_SEGMENTS;
        let path = channel.layer(0., -1., 3., false, &mut budget).unwrap();
        assert_eq!(path.segments[0].from(), Point2::new(8., 17.));
        assert_eq!(path.at, Point2::new(8., 17.));
        let corners = channel.leftovers();
        assert_eq!(corners.len(), 2);
        for y in [-9.5, -6.5] {
            assert!(
                path.segments
                    .iter()
                    .any(|s| s.from().distance(Point2::new(-13.5, y)) < EPS)
            );
        }
        assert!(path.segments.iter().all(|s| s.from().x >= -13.5 - EPS));
        assert!(path.segments.windows(2).all(|p| p[0].to() == p[1].from()));
        assert!(path.depths.iter().all(|&z| z == -1.));
    }

    #[test]
    fn deep_layers_put_chip_stations_on_the_arc_and_bound_the_ramp() {
        let guide = curve(&[[10., 0., 1.], [-10., 0., 1.]], true);
        let slot = Slot {
            a: endpoints(&guide)[0],
            b: endpoints(&guide)[1],
            width: 2.,
            top: 0.,
            floor: -7.,
            ends: [SlotEnd::Round; 2],
        };
        let channel = Channel::new(guide, slot, &[], 1., 0., -7.).unwrap();
        let mut budget = 2;
        assert!(channel.layer(-6., -7., 0.5, true, &mut budget).is_err());
        budget = MAX_SEGMENTS;
        let path = channel.layer(-6., -7., 0.5, true, &mut budget).unwrap();
        let mut stations = 0;
        for (i, segment) in path.segments.iter().enumerate() {
            let drop = path.depths[i] - path.depths[i + 1];
            assert!(
                drop >= 0.
                    && drop <= segment.length() * chipwise_trig::tan(0.5_f64.to_radians()) + EPS
            );
            if drop == 0. {
                assert!(segment.length() <= CHIP_STATION_SPACING_MM);
                stations += 1;
            }
            assert!((segment.point_at(0.5).length() - 10.).abs() < EPS);
        }
        assert_eq!(stations, 14);
        assert_eq!(path.at, slot.a);
    }

    #[test]
    fn reject_crossing_caps_even_if_the_wall_radii_are_positive() {
        // A nearly complete circle with two caps closer than one width.
        let phi = 170_f64.to_radians();
        let (sin, cos) = chipwise_trig::sin_cos(phi);
        let b = chipwise_trig::tan(phi / 4.);
        let source = curve(
            &[[10., 0., 1.], [-10., 0., b], [-10. * cos, -10. * sin, 0.]],
            false,
        );
        assert!(parallel(&source, 2.).is_ok());
        assert!(validate_band(&source, 2., [SlotEnd::Round; 2]).is_err());
    }
}
