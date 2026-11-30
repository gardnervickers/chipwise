//! A third-party geometry fixture: a hollow, straight annular milling head.
//! Both cylindrical rims and the front annular face can cut. Nothing inside
//! the bore cuts. All geometry access uses the public plug-in API.
use chipwise_engagement::{
    Bounds, EngagementModel, Move, Point, Settings, Status, Tool,
    geometry::{ContactProbe, CutterGeometry, GeometryCatalog, SectorContact, SectorMotion},
};
use std::f64::consts::PI;

const INNER: f64 = 2.0;
const OUTER: f64 = 4.0;
const HEIGHT: f64 = 3.0;
const BLOCK: Bounds = Bounds {
    min: [-20., -20., -8.],
    max: [20., 20., 8.],
};

struct Ring;

impl CutterGeometry for Ring {
    fn dimensions(&self) -> (f64, f64) {
        (OUTER, HEIGHT)
    }

    fn swept_column(&self, motion: &Move, fraction: f64, x: f64, y: f64, out: &mut Vec<[f64; 2]>) {
        let d: Point = std::array::from_fn(|a| motion.to[a] - motion.from[a]);
        let (px, py) = (x - motion.from[0], y - motion.from[1]);
        let length = d[0].hypot(d[1]);
        let mut pass = |entry: f64, exit: f64| {
            let lo = entry.max(0.0);
            let hi = exit.min(fraction);
            if lo > hi {
                return;
            }
            let a = motion.from[2] + d[2] * lo;
            let b = motion.from[2] + d[2] * hi;
            let height = f64::from(motion.dir) * HEIGHT;
            out.push([a.min(b) + height.min(0.), a.max(b) + height.max(0.)]);
        };
        if length == 0.0 {
            if (INNER..=OUTER).contains(&px.hypot(py)) {
                pass(0., fraction);
            }
            return;
        }
        let (ux, uy) = (d[0] / length, d[1] / length);
        let along = px * ux + py * uy;
        let offset = (px * uy - py * ux).abs();
        if offset > OUTER {
            return;
        }
        // The outer disk covers one interval of times. Remove its open bore
        // to obtain up to two disjoint windows, each with a continuous Z sweep.
        let half_chord = |radius: f64| ((radius - offset) * (radius + offset)).sqrt();
        let outer = half_chord(OUTER);
        if offset >= INNER {
            pass((along - outer) / length, (along + outer) / length);
        } else {
            let inner = half_chord(INNER);
            pass((along - outer) / length, (along - inner) / length);
            pass((along + inner) / length, (along + outer) / length);
        }
    }

    fn contact(&self, probe: &mut dyn ContactProbe, motion: SectorMotion) -> SectorContact {
        let mut hit = SectorContact::default();
        // Outward surface normal points toward the axis on the inner rim.
        let advancing_radius = if motion.radial > 0. { OUTER } else { INNER };
        if motion.radial != 0. {
            hit.depth_mm = probe.length(advancing_radius, 0., HEIGHT);
            hit.swept_area_mm2_per_rad =
                hit.depth_mm * advancing_radius * motion.radial.abs() * motion.mean_cosine;
        }
        let annular_area_per_rad = 0.5 * (OUTER.powi(2) - INNER.powi(2));
        for i in 0..motion.bands {
            let radial_fraction = (i as f64 + 0.5) / motion.bands as f64;
            let r = (INNER.powi(2) + 2.0 * annular_area_per_rad * radial_fraction).sqrt();
            if motion.axial < 0. && probe.face(r, 0., false) {
                hit.projected_area_mm2_per_rad += annular_area_per_rad / motion.bands as f64;
            }
            if motion.rapid && !hit.body_overlap {
                hit.body_overlap = probe.length(r, 0., HEIGHT) > 0.;
            }
        }
        hit.swept_area_mm2_per_rad += (-motion.axial).max(0.) * hit.projected_area_mm2_per_rad;
        hit
    }
}

fn feed(tool: Tool, from: Point, to: Point, dir: i8) -> Move {
    Move {
        from,
        to,
        dir,
        tool: Some(tool),
        rapid: false,
    }
}

fn model(stock: Bounds, program: impl FnOnce(Tool) -> Vec<Move>) -> EngagementModel {
    let mut catalog = GeometryCatalog::default();
    let tool = catalog.register(Ring).unwrap();
    EngagementModel::with_geometries(
        vec![stock],
        program(tool),
        Settings {
            angular_step_deg: 0.5,
            profile_bands: 32,
        },
        catalog,
    )
    .unwrap()
}

fn near(actual: Option<f64>, expected: f64, tolerance: f64) {
    let actual = actual.unwrap();
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected} ± {tolerance}, got {actual}"
    );
}

#[test]
fn short_annular_sweep_leaves_a_lens_then_consumes_it() {
    let ring = model(BLOCK, |t| vec![feed(t, [0., 0., -2.], [8., 0., -2.], 1)]);
    // After 2 mm of travel, the uncut lens is the intersection of the 2 mm
    // bore circles at the start and end centers: it contains (1,0), but
    // neither (-1.5,0) nor (3.5,0). A solid disk would erase the lens.
    let column = |x, f| ring.stock().intervals(x, 0., 0, f, -4., 4.);
    assert_eq!(column(1., 0.25), vec![[-4., 4.]]);
    for x in [-1.5, 3.5] {
        assert_eq!(column(x, 0.25), vec![[-4., -2.], [1., 4.]]);
    }
    assert_eq!(column(1., 1.), vec![[-4., -2.], [1., 4.]]);
}

#[test]
fn inner_rim_shadows_itself_along_one_chord() {
    // The swept plan area is the capsule of the outer disk minus the overlap
    // of two bore disks separated by travel s. Its derivative is 2R +
    // sqrt(4r²-s²) up to s=2r, then 2R. This also explains axial invariance.
    let ring = model(BLOCK, |t| vec![feed(t, [0., 0., -2.], [8., 0., -2.], 1)]);
    for (travel, degrees) in [(0., 360.), (2., 300.), (4., 180.), (6., 180.)] {
        let reading = ring.sample_detailed(0, travel / 8.).unwrap();
        assert_eq!(reading.status, Status::Ok);
        near(reading.angle_deg, degrees, 1e-9);
        let width = 2. * OUTER + (4. * INNER.powi(2) - travel * travel).max(0.).sqrt();
        let section_area = width * HEIGHT;
        near(reading.swept_area_mm2, section_area, 1e-9);
        // A synthetic scalar work balance: N/mm² * mm³/min / (mm/min) = N.
        // Compare with the analytic width, independently of the measured angle.
        let (energy, feed_rate, reference_speed) = (900., 120., 60000.);
        let force_n = energy * reading.removal_rate_mm3_min(feed_rate).unwrap() / reference_speed;
        near(
            Some(force_n),
            energy * section_area * feed_rate / reference_speed,
            1e-8,
        );
    }
    // A toolpath translator can split a straight cut. Both representations
    // should see the same inner-rim shadow at the seam and later on.
    let split = model(BLOCK, |t| {
        vec![
            feed(t, [0., 0., -2.], [2., 0., -2.], 1),
            feed(t, [2., 0., -2.], [8., 0., -2.], 1),
        ]
    });
    for (a, b) in [(0.25, 0.), (0.5, 1. / 3.), (0.75, 2. / 3.)] {
        let one = ring.sample(0, a).unwrap();
        let two = split.sample(1, b).unwrap();
        near(two.angle_deg, one.angle_deg.unwrap(), 1e-9);
        near(two.swept_area_mm2, one.swept_area_mm2.unwrap(), 1e-9);
    }
}

#[test]
fn only_the_inner_rim_meets_the_remaining_island() {
    // At tip X=0 the island intersects the inner circle from 120° to 180°
    // and lies entirely inside the outer rim. Fresh projected width is
    // r*(sin(120°)-sin(180°)) = sqrt(3) mm in this sector.
    let island = Bounds {
        min: [-2.2, 0., -7.],
        max: [-1., 2.1, 7.],
    };
    for dir in [-1, 1] {
        let ring = model(island, |t| {
            vec![feed(t, [-0.2, 0., 0.], [0.2, 0., 0.], dir)]
        });
        let reading = ring.sample(0, 0.5).unwrap();
        near(reading.angle_deg, 60., 1e-9);
        near(reading.swept_area_mm2, 3.0_f64.sqrt() * HEIGHT, 1e-9);
        assert_eq!(reading.contact_arcs_deg.len(), 1);
        near(Some(reading.contact_arcs_deg[0][0]), 120., 1e-9);
        near(Some(reading.contact_arcs_deg[0][1]), 180., 1e-9);
    }
}

#[test]
fn full_and_half_annular_plunges_retain_the_center_post_from_either_side() {
    for dir in [-1, 1] {
        for coverage in [1., 0.5] {
            let mut block = BLOCK;
            if coverage == 0.5 {
                block.min[1] = 0.;
            }
            let sign = f64::from(dir);
            let ring = model(block, |t| {
                vec![feed(t, [0., 0., sign * 10.], [0., 0., 0.], dir)]
            });
            let reading = ring.sample(0, 0.5).unwrap();
            let annulus = PI * (OUTER.powi(2) - INNER.powi(2));
            near(reading.swept_area_mm2, coverage * annulus, 1e-9);
            near(
                reading.end_contact_fraction,
                coverage * annulus / (PI * OUTER.powi(2)),
                1e-9,
            );
            near(reading.angle_deg, 0., 1e-9);
            assert_eq!(
                ring.stock().intervals(0., 0., 1, 0., -8., 8.),
                vec![[-8., 8.]]
            );
            let uncut = if dir > 0 { [-8., 0.] } else { [0., 8.] };
            assert_eq!(ring.stock().intervals(0., 3., 1, 0., -8., 8.), vec![uncut]);
        }
    }
}

#[test]
fn a_rapid_over_a_center_post_only_hits_stock_when_the_ring_reaches_it() {
    let post = Bounds {
        min: [-0.4, -0.4, -8.],
        max: [0.4, 0.4, 8.],
    };
    let ring = model(post, |t| {
        [0., 3.]
            .into_iter()
            .map(|x| Move {
                rapid: true,
                ..feed(t, [x, 0., 5.], [x, 0., -2.], 1)
            })
            .collect()
    });
    for (index, hit) in [(0, false), (1, true)] {
        let reading = ring.sample(index, 0.5).unwrap();
        assert_eq!(reading.rapid_contact, Some(hit));
        near(reading.swept_area_mm2, 0., 0.);
    }
    assert_eq!(
        ring.stock().intervals(0., 0., 2, 0., -8., 8.),
        vec![[-8., 8.]]
    );
}
