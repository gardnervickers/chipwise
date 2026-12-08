//! Checks that every stock model must pass, written against [StockView] so
//! they run on any implementation, in this crate or outside it.
//!
//! [check] takes a fresh snapshot of a box blank, cuts one slot in it with a
//! flat cutter, and tests the four properties listed on
//! [crate::StockModel]: sound certificates, conservative commits, immutable
//! snapshots and determinism. It also measures how often the model proves a
//! region clear that is clear by construction. A model that proves nothing
//! is sound and plans nothing, so the rate is reported, not judged.

use std::sync::Arc;

use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};

use crate::{CommitOptions, Occupancy, Presence, Region, StockView, ToolTable};

const POINTS: usize = 6_000;
const REGIONS: usize = 400;
const REGION_SAMPLES: usize = 48;
const PROBE_TOLERANCE_MM: f64 = 0.02;
const MAX_VIOLATIONS: usize = 24;

/// What [check] found.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Why the model could not commit the test cut, if it could not. The
    /// commit checks are then skipped.
    pub commit_error: Option<String>,
    /// Regions that are clear by construction, and how many of them the
    /// model proved clear.
    pub known_clear: usize,
    pub proved_clear: usize,
    /// Every broken property found, up to a limit.
    pub violations: Vec<String>,
}

impl Report {
    /// The share of regions known to be clear that the model proved clear.
    pub fn resolve_rate(&self) -> f64 {
        if self.known_clear == 0 {
            0.0
        } else {
            self.proved_clear as f64 / self.known_clear as f64
        }
    }

    fn fail(&mut self, message: impl FnOnce() -> String) {
        if self.violations.len() < MAX_VIOLATIONS {
            self.violations.push(message());
        }
    }
}

/// The slot the test cuts: a flat cutter of `radius` plunges at `from` to
/// `depth` and feeds to `to`.
#[derive(Clone, Copy, Debug)]
struct Slot {
    from: Point3,
    to: Point3,
    radius: f64,
    top: f64,
}

impl Slot {
    fn new(blank: Aabb3) -> Self {
        let size = blank.extent();
        let centre = blank.center();
        let depth = blank.max.z - 0.4 * size.z;
        Self {
            from: Point3::new(blank.min.x + 0.3 * size.x, centre.y, depth),
            to: Point3::new(blank.min.x + 0.7 * size.x, centre.y, depth),
            radius: size.x.min(size.y) / 8.0,
            top: blank.max.z,
        }
    }

    /// Signed distance to the cutter's sweep: a stadium around the slot's
    /// centre line, from the cut depth upward. Negative inside. A lower
    /// bound in magnitude, which is all the checks need.
    fn distance(&self, point: Point3) -> f64 {
        let along = self.to - self.from;
        let t = ((point - self.from).dot(along) / along.length_squared()).clamp(0.0, 1.0);
        let nearest = self.from + along * t;
        let lateral = (point - nearest).truncate().length() - self.radius;
        lateral.max(self.from.z - point.z)
    }

    fn path(&self, tool: &ToolId) -> Toolpath {
        let above = Point3::new(self.from.x, self.from.y, self.top + 2.0);
        let cut = |from, to| Move {
            curve: Curve3::line(from, to).expect("distinct slot points"),
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(600.0),
            tag: Default::default(),
        };
        Toolpath {
            op: OpId("conformance slot".into()),
            tool: tool.clone(),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![cut(above, self.from), cut(self.from, self.to)],
            }],
            tolerance: Default::default(),
        }
    }

    fn tool(&self, blank: Aabb3) -> Assembly {
        // The flute covers the whole blank height, so only the cutter can
        // meet stock.
        let flute = blank.extent().z + 4.0;
        Assembly::new(
            Cutter::new(
                CutterShape::Flat {
                    diameter: 2.0 * self.radius,
                },
                flute,
            )
            .expect("valid flat cutter"),
            AssemblyGeometry {
                stickout: flute + 2.0,
                shank_diameter: 2.0 * self.radius,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .expect("valid assembly")
    }
}

/// Run every check on `stock`, a fresh snapshot of a box blank with these
/// `bounds`. The blank should be at least a few millimetres on each side and
/// many times the model's pitch.
pub fn check(stock: Arc<dyn StockView>, bounds: Aabb3) -> Report {
    let mut report = Report::default();
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let error = stock.sampling_error();
    if !error.is_finite() || error < 0.0 {
        report.fail(|| format!("sampling_error is {error}"));
        return report;
    }
    let reach = bounds.expanded(2.0);
    let points: Vec<Point3> = (0..POINTS).map(|_| random.point(reach)).collect();

    // The blank agrees with its closed form away from its surface.
    let before = occupancy(stock.as_ref(), &points, &mut report);
    for (&point, sample) in points.iter().zip(&before) {
        let distance = box_distance(bounds, point);
        if distance.abs() > error + 1e-9 && sample.inside != (distance < 0.0) {
            report.fail(|| {
                format!(
                    "blank: {point:?} is {distance:.4} mm from the surface but inside = {}",
                    sample.inside
                )
            });
        }
    }
    determinism(&stock, &points, &[], "blank", &mut report);

    let slot = Slot::new(bounds);
    let tool = ToolId("conformance flat".into());
    let mut tools = ToolTable::new();
    tools.insert(tool.clone(), slot.tool(bounds));
    let options = CommitOptions::default();
    let slack = error + options.budget.total() + 1e-6;
    let regions = regions(&slot, bounds, slack + 0.05, &mut random);
    let probes_before = probes(stock.as_ref(), &regions);
    let cut = match stock.commit(&slot.path(&tool), &tools, options) {
        Ok(cut) => cut,
        Err(error) => {
            report.commit_error = Some(error.to_string());
            certificates(stock.as_ref(), &regions, &mut random, "blank", &mut report);
            return report;
        }
    };

    // Immutable snapshots: the blank answers as it did before the commit.
    if !same(&occupancy(stock.as_ref(), &points, &mut report), &before) {
        report.fail(|| "the commit changed the occupancy of its predecessor".into());
    }
    if probes(stock.as_ref(), &regions) != probes_before {
        report.fail(|| "the commit changed a certificate of its predecessor".into());
    }

    // Conservative commits.
    let after = occupancy(cut.as_ref(), &points, &mut report);
    for ((&point, was), now) in points.iter().zip(&before).zip(&after) {
        let to_sweep = slot.distance(point);
        if now.inside && !was.inside {
            report.fail(|| format!("commit added material at {point:?}"));
        } else if was.inside && !now.inside && to_sweep > slack {
            report.fail(|| {
                format!("commit removed {point:?}, {to_sweep:.4} mm outside the cutter's sweep")
            });
        } else if now.inside && to_sweep < -slack {
            report.fail(|| {
                format!(
                    "commit kept {point:?}, {:.4} mm inside the cutter's sweep",
                    -to_sweep
                )
            });
        }
    }
    match cut.last_commit() {
        None => report.fail(|| "the successor has no commit record".into()),
        Some(record) => {
            if !record.collisions.is_empty() {
                report.fail(|| format!("a cutter-only cut reported {:?}", record.collisions));
            }
            if !(record.removed_mm3 > 0.0) {
                report.fail(|| format!("the cut removed {} mm3", record.removed_mm3));
            }
        }
    }

    certificates(cut.as_ref(), &regions, &mut random, "cut", &mut report);
    for region in &regions {
        if region.known_clear {
            report.known_clear += 1;
            report.proved_clear +=
                usize::from(cut.probe(&region.region, PROBE_TOLERANCE_MM).is_clear());
        }
    }
    determinism(&cut, &points, &regions, "cut", &mut report);
    report
}

struct Candidate {
    region: Region,
    /// Farther than the model's error inside the slot or outside the blank.
    known_clear: bool,
}

/// Boxes, axial cylinders and flat cutter sweeps: some inside the slot, some
/// in solid stock, some across the boundary and some outside the blank.
fn regions(slot: &Slot, blank: Aabb3, margin: f64, random: &mut Random) -> Vec<Candidate> {
    let reach = blank.expanded(2.0);
    let clear = |low: Point3, high: Point3| {
        // The sweep is convex, so a box with every corner inside lies inside.
        let in_slot = (0..8).all(|i| {
            let corner = Point3::new(
                if i & 1 == 0 { low.x } else { high.x },
                if i & 2 == 0 { low.y } else { high.y },
                if i & 4 == 0 { low.z } else { high.z },
            );
            slot.distance(corner) < -margin
        });
        let outside = low.cmpgt(blank.max + Vec3::splat(margin)).any()
            || high.cmplt(blank.min - Vec3::splat(margin)).any();
        in_slot || outside
    };
    let mut result = Vec::with_capacity(REGIONS);
    while result.len() < REGIONS {
        // Half the regions start in the slot, where clearance is expected.
        let centre = if result.len() % 2 == 0 {
            let t = random.unit();
            let lift = random.unit() * (slot.top - slot.from.z);
            slot.from + (slot.to - slot.from) * t + Vec3::new(0.0, 0.0, lift)
        } else {
            random.point(reach)
        };
        let half = Vec3::new(
            0.1 + 1.2 * random.unit(),
            0.1 + 1.2 * random.unit(),
            0.1 + 1.2 * random.unit(),
        ) * (slot.radius / 2.0).min(1.0);
        let (low, high) = (centre - half, centre + half);
        let round = half.x.min(half.y);
        let region = match result.len() % 3 {
            0 => Region::Box(Aabb3 {
                min: low,
                max: high,
            }),
            1 => Region::Cylinder {
                start: Point3::new(centre.x, centre.y, low.z),
                end: Point3::new(centre.x, centre.y, high.z),
                radius: round,
            },
            _ => Region::FlatCutterSweep {
                from: Point3::new(low.x + round, centre.y, low.z),
                to: Point3::new(high.x - round, centre.y, low.z),
                axis: Unit3::Z,
                radius: round,
                flute: 2.0 * half.z,
            },
        };
        result.push(Candidate {
            region,
            known_clear: clear(low, high),
        });
    }
    result
}

/// Sound certificates: a region proved clear holds no stock deeper inside
/// it than the tolerance plus the sampling error, and a witness lies in or
/// beside its region.
fn certificates(
    stock: &dyn StockView,
    regions: &[Candidate],
    random: &mut Random,
    stage: &str,
    report: &mut Report,
) {
    let error = stock.sampling_error();
    for candidate in regions {
        let region = candidate.region;
        let bounds = region_bounds(&region);
        match stock.probe(&region, PROBE_TOLERANCE_MM) {
            Presence::Unknown => {}
            Presence::Material { witness, depth_mm } => {
                if !bounds.expanded(error + 1e-6).contains_point(witness) {
                    report.fail(|| format!("{stage}: witness {witness:?} is outside {region:?}"));
                }
                if !(depth_mm >= 0.0) {
                    report.fail(|| format!("{stage}: witness depth {depth_mm} in {region:?}"));
                }
            }
            Presence::Clear => {
                let inside: Vec<Point3> = (0..REGION_SAMPLES)
                    .map(|_| random.point(bounds))
                    .filter(|&point| region_depth(&region, point) > PROBE_TOLERANCE_MM + error)
                    .collect();
                for (point, sample) in inside.iter().zip(occupancy(stock, &inside, report)) {
                    if sample.inside {
                        report.fail(|| {
                            format!("{stage}: {region:?} was proved clear but holds {point:?}")
                        });
                    }
                }
            }
        }
    }
}

/// The same questions give the same bits again, and from other threads.
fn determinism(
    stock: &Arc<dyn StockView>,
    points: &[Point3],
    regions: &[Candidate],
    stage: &str,
    report: &mut Report,
) {
    let ask = |stock: &dyn StockView| {
        let mut silent = Report::default();
        (
            bits(&occupancy(stock, points, &mut silent)),
            probes(stock, regions),
            stock.sampling_error().to_bits(),
        )
    };
    let first = ask(stock.as_ref());
    let agree = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| ask(stock.as_ref()) == first))
            .collect();
        threads
            .into_iter()
            .all(|thread| thread.join().unwrap_or(false))
    });
    if !agree || ask(stock.as_ref()) != first {
        report.fail(|| format!("{stage}: repeated questions gave different answers"));
    }
}

fn occupancy(stock: &dyn StockView, points: &[Point3], report: &mut Report) -> Vec<Occupancy> {
    stock
        .occupied_batch(points)
        .into_iter()
        .zip(points)
        .map(|(sample, point)| {
            sample.unwrap_or_else(|error| {
                report.fail(|| format!("occupied({point:?}) failed: {error}"));
                Occupancy {
                    inside: false,
                    distance_lower_bound_mm: None,
                }
            })
        })
        .collect()
}

fn bits(samples: &[Occupancy]) -> Vec<(bool, Option<u64>)> {
    samples
        .iter()
        .map(|sample| {
            (
                sample.inside,
                sample.distance_lower_bound_mm.map(f64::to_bits),
            )
        })
        .collect()
}

fn same(a: &[Occupancy], b: &[Occupancy]) -> bool {
    bits(a) == bits(b)
}

fn probes(stock: &dyn StockView, regions: &[Candidate]) -> Vec<(u8, [u64; 4])> {
    regions
        .iter()
        .map(
            |candidate| match stock.probe(&candidate.region, PROBE_TOLERANCE_MM) {
                Presence::Clear => (0, [0; 4]),
                Presence::Unknown => (1, [0; 4]),
                Presence::Material { witness, depth_mm } => (
                    2,
                    [
                        witness.x.to_bits(),
                        witness.y.to_bits(),
                        witness.z.to_bits(),
                        depth_mm.to_bits(),
                    ],
                ),
            },
        )
        .collect()
}

/// Signed distance to a box's surface, negative inside.
fn box_distance(bounds: Aabb3, point: Point3) -> f64 {
    let outside = (bounds.min - point).max(point - bounds.max);
    let beyond = outside.max(Vec3::ZERO).length();
    if beyond > 0.0 {
        beyond
    } else {
        outside.max_element()
    }
}

fn region_bounds(region: &Region) -> Aabb3 {
    match *region {
        Region::Box(bounds) => bounds,
        Region::Cylinder { start, end, radius } => {
            Aabb3::from_points([start, end]).expanded(radius)
        }
        Region::FlatCutterSweep {
            from,
            to,
            axis,
            radius,
            flute,
        } => {
            let top = axis.get() * flute;
            Aabb3::from_points([from, to, from + top, to + top]).expanded(radius)
        }
    }
}

/// How far inside the region a point lies; negative outside. A lower bound.
fn region_depth(region: &Region, point: Point3) -> f64 {
    let stadium = |from: Point3, to: Point3, axis: Vec3, radius: f64, length: f64| {
        let along = to - from;
        let t = if along.length_squared() > 0.0 {
            ((point - from).dot(along) / along.length_squared()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let offset = point - (from + along * t);
        let axial = offset.dot(axis);
        let radial = (offset - axis * axial).length();
        (radius - radial).min(axial).min(length - axial)
    };
    match *region {
        Region::Box(bounds) => -box_distance(bounds, point),
        Region::Cylinder { start, end, radius } => {
            let axis = (end - start).normalize();
            stadium(start, start, axis, radius, (end - start).length())
        }
        Region::FlatCutterSweep {
            from,
            to,
            axis,
            radius,
            flute,
        } => stadium(from, to, axis.get(), radius, flute),
    }
}

/// A fixed-seed generator, so every run asks the same questions.
struct Random(u64);

impl Random {
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn point(&mut self, bounds: Aabb3) -> Point3 {
        let size = bounds.extent();
        bounds.min + Vec3::new(self.unit(), self.unit(), self.unit()) * size
    }
}
