use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use chipwise_geom::{Aabb3, Point3, TriMesh, Unit3, Vec3, glam::DQuat};
use chipwise_stockview::{
    BandObservation, CuttingBand, Occupancy, Presence, ProbeResult, Region, StockError, StockModel,
};

fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn bounds(min: Point3, max: Point3) -> Aabb3 {
    Aabb3 { min, max }
}

fn cube(center: Point3) -> Aabb3 {
    bounds(center - Point3::splat(0.2), center + Point3::splat(0.2))
}

struct Boxes {
    solids: Vec<Aabb3>,
    enclosure: Aabb3,
    removed: Option<Aabb3>,
    withhold_box_proof: bool,
    sampling_error_mm: f64,
    inset_certificates: bool,
    native_witness: Option<Presence>,
    point_reads: AtomicUsize,
    certificate_reads: AtomicUsize,
}

impl Boxes {
    fn new(solids: Vec<Aabb3>, slack: f64) -> Self {
        let enclosure = solids.iter().fold(solids[0], |acc, item| {
            bounds(acc.min.min(item.min), acc.max.max(item.max))
        });
        Self {
            solids,
            enclosure: enclosure.expanded(slack),
            removed: None,
            withhold_box_proof: false,
            sampling_error_mm: 0.0,
            inset_certificates: false,
            native_witness: None,
            point_reads: AtomicUsize::new(0),
            certificate_reads: AtomicUsize::new(0),
        }
    }

    fn depth(&self, point: Point3) -> f64 {
        self.solids
            .iter()
            .map(|solid| (point - solid.min).min(solid.max - point).min_element())
            .fold(f64::NEG_INFINITY, f64::max)
    }
}

impl StockModel for Boxes {
    fn bounds(&self) -> Aabb3 {
        self.enclosure
    }

    fn pitch(&self) -> f64 {
        0.01
    }

    fn sampling_error(&self) -> f64 {
        self.sampling_error_mm
    }

    fn contains(&self, point: Point3) -> bool {
        self.depth(point) >= 0.0
    }

    fn occupancy(&self, point: Point3) -> Occupancy {
        self.point_reads.fetch_add(1, Relaxed);
        let depth = self.depth(point);
        Occupancy {
            inside: depth >= 0.0,
            distance_lower_bound_mm: (self.sampling_error_mm == 0.0 && depth >= 0.0)
                .then_some(depth),
        }
    }

    fn height(&self, _: Point3, _: Unit3) -> Result<Option<f64>, StockError> {
        unreachable!("bands do not query heights")
    }

    fn mesh(&self) -> Result<Option<TriMesh>, StockError> {
        unreachable!("bands do not build a mesh")
    }

    fn probe_native(&self, region: &Region, tolerance: f64) -> ProbeResult {
        self.certificate_reads.fetch_add(1, Relaxed);
        if let Region::FlatCutterSweep { .. } = region
            && let Some(presence) = self.native_witness
        {
            return ProbeResult {
                presence,
                columns_tested: 0,
            };
        }
        let clear = match *region {
            Region::Box(mut cell) if !self.withhold_box_proof => {
                if self.inset_certificates {
                    cell = cell.expanded(-(self.sampling_error_mm + tolerance));
                }
                self.solids.iter().all(|solid| !solid.intersects(&cell))
            }
            Region::FlatCutterSweep {
                from,
                to,
                axis,
                radius,
                flute,
            } if self.inset_certificates && from == to && axis == Unit3::Z => {
                let inset = self.sampling_error_mm + tolerance;
                let low = from.z + inset;
                let high = from.z + flute - inset;
                self.solids.iter().all(|solid| {
                    let gap = (solid.min - from).max(from - solid.max).max(Vec3::ZERO);
                    low > solid.max.z || high < solid.min.z || gap.x.hypot(gap.y) > radius - inset
                })
            }
            Region::CutHistoryBox(cell) => self
                .removed
                .is_some_and(|cut| cut.min.cmple(cell.min).all() && cut.max.cmpge(cell.max).all()),
            _ => false,
        };
        ProbeResult::certificate(clear)
    }
}

fn line(to: Point3, radius_mm: f64, low_mm: f64, high_mm: f64) -> CuttingBand {
    CuttingBand {
        from: Point3::ZERO,
        to,
        axis: Unit3::Z,
        radius_mm,
        low_mm,
        high_mm,
    }
}

fn check_hit(band: CuttingBand, stock: &Boxes, fraction: f64, point: Point3, margin: f64) {
    assert!((0.0..=1.0).contains(&fraction));
    if band.from == band.to {
        assert_eq!(fraction, 0.0);
    }
    let delta = point - band.from.lerp(band.to, fraction);
    let axis = band.axis.get();
    let z = delta.dot(axis);
    let radial = delta.cross(axis).length();
    assert!(margin > 0.0);
    assert!(
        margin
            <= (band.radius_mm - radial)
                .min(z - band.low_mm)
                .min(band.high_mm - z)
            && margin <= stock.depth(point),
        "band {band:?}, point {point:?}, axial {z}, radial {radial}, margin {margin}"
    );
}

// March only a contiguous clear prefix. Any inconclusive interval remains
// in the bracket. A later hit can qualify only inside the distance budget.
fn bracket(band: CuttingBand, stock: &Boxes, width: f64, first_touch: f64) -> (usize, bool) {
    let distance = band.from.distance(band.to);
    let steps = (2.0 * distance / width).ceil() as usize;
    let part = |i| i as f64 / steps as f64;
    let position = |fraction| band.from.lerp(band.to, fraction);
    let mut clear_end = 0.0;
    for i in 0..steps {
        let (a, b) = (part(i), part(i + 1));
        let piece = CuttingBand {
            from: position(a),
            to: position(b),
            ..band
        };
        match piece.observe(stock) {
            BandObservation::Clear => {
                assert!(
                    b <= first_touch + 1e-12,
                    "false clearance at {b} past {first_touch}"
                );
                if a == clear_end {
                    clear_end = b;
                }
            }
            BandObservation::Interior {
                fraction,
                point,
                margin_mm,
            } => {
                check_hit(piece, stock, fraction, point, margin_mm);
                let hit = a + (b - a) * fraction;
                check_hit(band, stock, hit, point, margin_mm * 0.999);
                assert!(clear_end <= first_touch && first_touch <= hit);
                if position(hit).distance(position(clear_end)) <= width {
                    return (i + 1, true);
                }
            }
            _ => {}
        }
        if position(b).distance(position(clear_end)) > width {
            return (i + 1, false);
        }
    }
    (steps, false)
}

#[test]
fn lead_in_brackets_tight_and_loose_boxes() {
    let band = line(p(12.0, 0.0, 0.0), 1.0, 1.0, 3.0);
    let rear = bounds(p(8.0, -0.2, 1.5), p(9.0, 0.2, 2.5));
    let lead = bounds(p(4.25, -0.2, 1.5), p(4.35, 0.2, 2.5));
    for slack in [0.0, 0.25] {
        for (solids, first) in [(vec![rear], 7.0), (vec![rear, lead], 3.25)] {
            let stock = Boxes::new(solids, slack);
            let outcome = bracket(band, &stock, 0.25, first / 12.0);
            assert!(outcome.1, "{outcome:?} slack={slack} first={first}");
        }
    }
}

#[test]
fn signed_channel_brackets() {
    let walls = [
        bounds(p(-10.0, -20.0, -1.0), p(-3.0, 20.0, 7.0)),
        bounds(p(3.0, -20.0, -1.0), p(10.0, 20.0, 7.0)),
    ];
    let mut qualified = 0;
    let mut unresolved = Vec::new();
    let mut max_queries = 0;
    let mut max_points = 0;
    let mut max_certificates = 0;
    for axis in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
        let rotation = DQuat::from_rotation_arc(Vec3::Z, axis);
        let rotate_box = |wall: Aabb3| {
            // Signed cardinal test frames permute the box coordinates.
            let rotate = |point: Point3| (rotation * point).round();
            let (a, b) = (rotate(wall.min), rotate(wall.max));
            bounds(a.min(b), a.max(b))
        };
        for sign in [1.0, -1.0] {
            for radius in [0.35, 0.75, 1.25] {
                for slope in [0.0, 0.4, 0.9] {
                    for rise in [0.0, 0.12] {
                        let stock = Boxes::new(walls.map(rotate_box).to_vec(), 0.25);
                        let band = CuttingBand {
                            axis: Unit3::new(axis).unwrap(),
                            ..line(
                                rotation * p(6.0 * sign, 6.0 * slope, 6.0 * rise),
                                radius,
                                0.5,
                                2.5,
                            )
                        };
                        let (queries, found) = bracket(band, &stock, 0.2, (3.0 - radius) / 6.0);
                        qualified += usize::from(found);
                        if !found {
                            unresolved.push((axis, sign, radius, slope, rise));
                        }
                        max_queries = max_queries.max(queries);
                        max_points = max_points.max(stock.point_reads.load(Relaxed));
                        max_certificates =
                            max_certificates.max(stock.certificate_reads.load(Relaxed));
                    }
                }
            }
        }
    }
    eprintln!(
        "qualified {qualified}/216, max {max_queries} queries, {max_points} points, {max_certificates} certificates"
    );
    assert!(unresolved.is_empty(), "{unresolved:?}");
}

#[test]
fn interrupted_wall_requires_same_station_and_gap_certificate() {
    let lower = cube(p(3.0, 0.0, 1.0));
    let upper = cube(p(3.0, 0.0, 5.0));
    let shifted = cube(p(9.0, 0.0, 5.0));
    let at = |x, low, high| {
        let tip = p(x, 0.0, 0.0);
        CuttingBand {
            from: tip,
            ..line(tip, 1.0, low, high)
        }
    };
    let qualifies = |stock: &Boxes, x| {
        matches!(
            at(x, 0.5, 1.5).observe(stock),
            BandObservation::Interior { .. }
        ) && matches!(
            at(x, 4.5, 5.5).observe(stock),
            BandObservation::Interior { .. }
        ) && at(x, 2.0, 4.0).observe(stock) == BandObservation::Clear
    };
    let mut stacked = Boxes::new(vec![lower, upper], 0.25);
    assert!(qualifies(&stacked, 3.0));
    assert!(!qualifies(&stacked, 9.0));
    stacked.withhold_box_proof = true;
    assert_eq!(
        at(3.0, 2.0, 4.0).observe(&stacked),
        BandObservation::Unresolved
    );
    assert!(!qualifies(&stacked, 3.0));
    let offset = Boxes::new(vec![lower, shifted], 0.25);
    assert!(!qualifies(&offset, 3.0));
    assert!(!qualifies(&offset, 9.0));
}

#[test]
fn finite_caps_and_evidence_strength_use_the_original_pose() {
    let stock = Boxes::new(vec![cube(p(0.0, 0.0, 2.3))], 0.1);
    let short = line(Point3::ZERO, 1.0, 0.0, 1.9);
    assert_eq!(short.observe(&stock), BandObservation::Clear);
    let full = CuttingBand {
        high_mm: 2.5,
        ..short
    };
    let ramp = CuttingBand {
        to: p(0.2, 0.0, -0.6),
        ..full
    };
    let reverse = CuttingBand {
        from: ramp.to,
        to: ramp.from,
        ..ramp
    };
    let inverted = CuttingBand {
        from: p(0.0, 0.0, 2.8),
        to: p(0.0, 0.0, 2.8),
        axis: Unit3::NEG_Z,
        low_mm: 0.1,
        high_mm: 1.1,
        ..full
    };
    let tilt = DQuat::from_axis_angle(Vec3::X, 0.53);
    let tilted = CuttingBand {
        from: p(0.0, 0.0, 2.3) - tilt * p(0.0, 0.0, 1.5),
        to: p(0.0, 0.0, 2.3) - tilt * p(0.0, 0.0, 1.5),
        axis: Unit3::new(tilt * Vec3::Z).unwrap(),
        ..full
    };
    for band in [full, ramp, reverse, inverted, tilted] {
        let BandObservation::Interior {
            fraction,
            point,
            margin_mm,
        } = band.observe(&stock)
        else {
            panic!("{band:?} did not find an interior point");
        };
        check_hit(band, &stock, fraction, point, margin_mm);
    }
    let mut sampled = stock;
    sampled.sampling_error_mm = 0.005;
    assert!(matches!(
        full.observe(&sampled),
        BandObservation::Sampled { fraction: 0.0, .. }
    ));
    sampled.removed = Some(sampled.enclosure);
    assert_eq!(full.observe(&sampled), BandObservation::Clear);
    for invalid in [
        CuttingBand {
            radius_mm: 0.0,
            ..full
        },
        CuttingBand {
            high_mm: -1.0,
            ..full
        },
        CuttingBand {
            low_mm: f64::NAN,
            ..full
        },
        CuttingBand {
            to: p(f64::INFINITY, 0.0, 0.0),
            ..full
        },
    ] {
        assert!(!invalid.proves_clear(&sampled, 0.01));
        assert_eq!(invalid.observe(&sampled), BandObservation::Unresolved);
    }
}

#[test]
fn a_native_witness_in_tiny_off_axis_stock_keeps_its_station() {
    let tilt = DQuat::from_axis_angle(Vec3::Y, 0.67);
    let axis = Unit3::new(tilt * Vec3::Z).unwrap();
    let band = CuttingBand {
        axis,
        ..line(p(4.25, 1.39, -0.17), 0.8, 0.1, 2.2)
    };
    let fraction = 0.386;
    let tip = band.from.lerp(band.to, fraction);
    let point = tip + tilt * p(-0.27, 0.31, 1.66);
    let extent = Point3::splat(0.000_03);
    let mut stock = Boxes::new(vec![bounds(point - extent, point + extent)], 0.25);
    stock.native_witness = Some(Presence::Material {
        witness: point,
        depth_mm: 0.000_03,
        fraction: Some(fraction),
    });
    assert!(!band.proves_clear(&stock, 0.01));
    assert_eq!(stock.certificate_reads.load(Relaxed), 1);
    assert_eq!(stock.point_reads.load(Relaxed), 0);
    let BandObservation::Interior {
        fraction: hit,
        point: witness,
        margin_mm,
    } = band.observe(&stock)
    else {
        panic!("validated native hit was dropped");
    };
    assert_eq!((hit, witness), (fraction, point));
    check_hit(band, &stock, hit, witness, margin_mm);
    assert_eq!(stock.point_reads.load(Relaxed), 1);

    stock.removed = Some(stock.enclosure);
    assert_eq!(band.observe(&stock), BandObservation::Clear);

    // A native probe may report a point beside the real band. Retaining
    // the same fraction cannot convert that report into a positive.
    let across = axis.get().cross(band.to - band.from).normalize();
    let beside = tip + 0.800_01 * across + 1.66 * axis.get();
    let mut stock = Boxes::new(
        vec![bounds(beside - extent * 0.1, beside + extent * 0.1)],
        0.25,
    );
    stock.native_witness = Some(Presence::Material {
        witness: beside,
        depth_mm: 0.0,
        fraction: Some(fraction),
    });
    let result = band.observe(&stock);
    assert!(matches!(
        result,
        BandObservation::Clear | BandObservation::Unresolved
    ));
}

#[test]
fn a_closed_tangent_can_never_yield_a_positive_margin() {
    let stock = Boxes::new(vec![bounds(p(-0.3, 1.0, 0.6), p(0.3, 1.3, 1.4))], 0.0);
    let band = line(Point3::ZERO, 1.0, 0.2, 1.8);
    assert!(matches!(
        band.observe(&stock),
        BandObservation::Sampled { fraction: 0.0, .. } | BandObservation::Unresolved
    ));
}

#[test]
fn strict_clearance_pays_sampling_allowance_in_probes_and_boxes() {
    let band = line(Point3::ZERO, 0.01, 0.0, 0.02);
    let tolerance = 1e-6;
    for center in [
        p(0.009, 0.0, 0.01),
        p(0.0, 0.0, 0.0005),
        p(0.0, 0.0, 0.0195),
    ] {
        let half = Vec3::splat(0.0001);
        let mut stock = Boxes::new(vec![bounds(center - half, center + half)], 0.03);
        stock.sampling_error_mm = 0.005;
        stock.inset_certificates = true;
        assert!(band.clear_at_stock_resolution(&stock, tolerance));
        assert!(!band.proves_clear(&stock, tolerance));
        assert_ne!(band.observe(&stock), BandObservation::Clear);
        let bare_cell = bounds(center - half, center + half);
        assert!(stock.probe_native(&Region::Box(bare_cell), 0.0).is_clear());
        assert!(
            !stock
                .probe_native(&Region::Box(bare_cell.expanded(0.005)), 0.0)
                .is_clear()
        );

        stock.sampling_error_mm = f64::NAN;
        assert!(!band.clear_at_stock_resolution(&stock, tolerance));
        assert!(!band.proves_clear(&stock, tolerance));
        assert_eq!(band.observe(&stock), BandObservation::Unresolved);
    }
}
