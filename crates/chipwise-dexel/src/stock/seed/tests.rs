use super::*;
use crate::{
    stock::{
        NEVER_CANCELED, ReplayInput, Settings,
        inspect::{Presence, Request, measure},
        planning::{self, SlabRadius},
        proof::{Clearance, Policy},
        sweep_input,
    },
    tool::Component,
};
use chipwise_geom::array::Pose;
use std::cell::Cell;

const ID: Transform = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

const FACES: [[u32; 3]; 12] = [
    [0, 2, 1],
    [1, 2, 3],
    [4, 5, 6],
    [5, 7, 6],
    [0, 1, 4],
    [1, 5, 4],
    [2, 6, 3],
    [3, 6, 7],
    [0, 4, 2],
    [2, 4, 6],
    [1, 3, 5],
    [3, 7, 5],
];

type Solid = (Point, Point);
const UNIT: Solid = ([0.; 3], [1.; 3]);

fn boxes(solids: &[Solid]) -> (Vec<Point>, Vec<[u32; 3]>) {
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for &(lo, hi) in solids {
        let offset = points.len() as u32;
        points.extend((0..8).map(|mask| std::array::from_fn(|i| [lo[i], hi[i]][(mask >> i) & 1])));
        faces.extend(FACES.map(|f| f.map(|i| i + offset)));
    }
    (points, faces)
}

fn source(solids: &[Solid]) -> PartMesh {
    let (points, faces) = boxes(solids);
    PartMesh::new(points, faces).unwrap()
}

fn budget() -> Budget<'static> {
    Budget::new(1_000_000, 32 << 20, &|| false)
}

fn class(prefix: &Prefix, b: Bounds) -> Class {
    prefix.classify(b, &mut budget()).unwrap()
}

fn point(prefix: &Prefix, p: Point) -> Class {
    class(prefix, Bounds::point(p))
}

fn settings(spacing: f64) -> Settings {
    Settings {
        spacing: Some(spacing),
        finish_tolerance: 1. / 128.,
    }
}

const WEB: Solid = ([0.75, 0.75, 1.125], [2.25, 2.25, 1.1875]);
const MIDDLE: Point = [1.5, 1.5, 1.15625];

fn blank(web: bool) -> PartMesh {
    let parts = [
        ([0., 0., 0.], [2.75, 4., 0.75]),
        ([0.75, 0.75, 1.75], [2.25, 2.25, 2.]),
        ([3., 0., 0.], [4.; 3]),
        WEB,
    ];
    source(&parts[..if web { 4 } else { 3 }])
}

#[test]
fn original_web_has_a_witness_even_when_the_rays_vote_air() {
    let query = Request::region([1.25, 1., 1.0625], [1.75, 2., 1.3125]);
    let opposing = Bounds {
        min: [2.25, 1., 2.6875],
        max: [2.75, 2., 2.9375],
    };
    for pitch in [0.5, 0.31, 0.125] {
        let mut keys = Vec::new();
        for web in [false, true] {
            let stock = planning::mesh_blank(&blank(web), settings(pitch)).unwrap();
            if pitch == 0.5 {
                assert!(!stock.contains(MIDDLE, 0.));
            }
            let proof = stock.proof().unwrap();
            assert_eq!(proof.uncertainty(), Some(0.));
            keys.push(proof.fingerprint().unwrap());
            assert_eq!(
                point(proof, MIDDLE),
                if web { Class::Solid } else { Class::Air }
            );
            assert_eq!(class(proof, opposing), Class::Air);
            let tangent = Bounds {
                min: [1.25, 1., WEB.1[2]],
                max: query.domain.local.max,
            };
            assert_eq!(
                class(proof, tangent),
                if web {
                    Class::Unknown(Reason::Boundary)
                } else {
                    Class::Air
                }
            );
            let report = measure(Ok(proof), query, &mut budget()).unwrap();
            assert_eq!(
                report.any,
                if web {
                    Presence::Material
                } else {
                    Presence::Clear
                }
            );
            if web {
                let p = report.solid.unwrap().local;
                assert!((0..3).all(|i| WEB.0[i] < p[i] && p[i] < WEB.1[i]));
            }
        }
        assert_ne!(keys[0], keys[1]);
    }
}

#[test]
fn nested_disconnected_and_interior_boxes_use_parity_not_triangle_absence() {
    let mut parts = vec![
        ([-3.; 3], [3.; 3]),
        ([-2.; 3], [2.; 3]),
        ([-1.; 3], [1.; 3]),
        ([4., -1., -1.], [6., 1., 1.]),
    ];
    for _ in 0..2 {
        let (v, mut f) = boxes(&parts);
        // The input convention permits winding to change on every face.
        for t in f.iter_mut().step_by(2) {
            t.swap(0, 2);
        }
        let proof = mesh(&PartMesh::new(v, f).unwrap()).unwrap();
        assert_eq!(
            class(
                &proof,
                Bounds {
                    min: [-0.5; 3],
                    max: [0.5; 3]
                }
            ),
            Class::Solid
        );
        assert_eq!(point(&proof, [1.5; 3]), Class::Air);
        assert_eq!(point(&proof, [2.5; 3]), Class::Solid);
        assert_eq!(point(&proof, [3.5, 0., 0.]), Class::Air);
        assert_eq!(point(&proof, [5., 0., 0.]), Class::Solid);
        for p in [[3., 1., 1.], [1., 1., 1.], [5., 1., 1.]] {
            assert_eq!(point(&proof, p), Class::Unknown(Reason::Boundary));
        }
        parts.reverse();
    }
}

#[test]
fn oblique_shell_matches_the_exact_inverse_shear_including_projected_edges() {
    // (u,v,w) -> (u+w,v+2w,w). Classify on a dyadic lattice against
    // strict inequalities, including ties on face diagonals and vertices.
    let (mut v, f) = boxes(&[UNIT]);
    for p in &mut v {
        p[0] += p[2];
        p[1] += 2. * p[2];
    }
    let proof = mesh(&PartMesh::new(v, f).unwrap()).unwrap();
    for x in 0..=8 {
        for y in 0..=12 {
            for z in 0..=4 {
                let q = [x - z, y - 2 * z, z];
                let expected = if q.iter().all(|i| (1..4).contains(i)) {
                    Class::Solid
                } else if q.iter().any(|i| !(0..=4).contains(i)) {
                    Class::Air
                } else {
                    Class::Unknown(Reason::Boundary)
                };
                let p = [x, y, z].map(|i| f64::from(i) / 4.);
                assert_eq!(point(&proof, p), expected, "{p:?}");
            }
        }
    }
    // Strict separation along a projected edge normal, within the
    // global box. Also challenge a tile crossing the same boundary.
    assert_eq!(
        class(
            &proof,
            Bounds {
                min: [0.1, 1.8, 0.75],
                max: [0.4, 2., 0.9]
            }
        ),
        Class::Air
    );
    assert_eq!(
        class(
            &proof,
            Bounds {
                min: [0.1, 1.8, 0.75],
                max: [0.8, 2., 0.9]
            }
        ),
        Class::Unknown(Reason::Boundary)
    );
}

#[test]
fn invalid_shells_never_supply_local_clearance() {
    let (v, mut f) = boxes(&[UNIT]);
    f.pop();
    let open = PartMesh::new(v, f).unwrap();
    assert!(mesh(&open).is_none());
    assert!(
        planning::mesh_blank(&open, settings(0.25))
            .unwrap()
            .proof()
            .is_none()
    );
    let (v, mut f) = boxes(&[UNIT]);
    f.push([0, 0, 0]);
    let dropped = PartMesh::new(v, f).unwrap();
    assert_ne!(
        dropped.surface_fingerprint(),
        source(&[UNIT]).surface_fingerprint()
    );
    assert!(mesh(&dropped).is_none());
    for other in [
        UNIT,
        ([0.25, 0.5, 0.75], [1.5, 1.25, 1.75]),
        ([1.; 3], [2.; 3]), // single shared vertex (pinched link)
        ([1., 1., 0.], [2., 2., 1.]),
        ([1., 0.25, 0.25], [2., 0.75, 0.75]), // coplanar partial face
        ([0.25, 0.25, -1.], [0.75, 0.75, 2.]), // pierces with no interior vertices
    ] {
        assert!(mesh(&source(&[UNIT, other])).is_none(), "{other:?}");
    }
}

#[test]
fn validation_and_classification_honor_budget_and_allow_a_clean_retry() {
    let original = blank(true);
    let count = Cell::new(0);
    let canceled = || {
        count.set(count.get() + 1);
        count.get() == 20
    };
    let mut interrupted = Budget::new(1_000_000, 32 << 20, &canceled);
    assert_eq!(
        mesh_until(&original, &mut interrupted).unwrap_err(),
        Stop::Canceled
    );
    assert_eq!(interrupted.stats().bytes, 0);
    assert!(original.closed_surface.get().is_none());
    let mut small = Budget::new(100, 512, &|| false);
    assert_eq!(
        mesh_until(&original, &mut small).unwrap_err(),
        Stop::Unknown(Reason::Memory)
    );
    assert!(original.closed_surface.get().is_none());
    let proof = mesh_until(&original, &mut budget()).unwrap().unwrap();
    assert_eq!(point(&proof, MIDDLE), Class::Solid);
    let mut short = Budget::new(3, 4096, &|| false);
    assert_eq!(
        proof.classify(Bounds::point(MIDDLE), &mut short),
        Err(Stop::Unknown(Reason::Work))
    );
    assert_eq!(
        mesh_until(&original, &mut Budget::new(100, 4096, &|| true)).unwrap_err(),
        Stop::Canceled
    );
}

#[test]
fn cylinder_caps_axis_and_rim_are_classified_independently_of_grid_bounds() {
    let bar = shape(StockShape::Cylinder {
        start: [0.; 3],
        end: [3., 4., 0.],
        radius: 1.,
    })
    .unwrap();
    assert_eq!(point(&bar, [1.5, 2., 0.]), Class::Solid);
    assert_eq!(point(&bar, [1.5, 2., 1.]), Class::Unknown(Reason::Boundary));
    assert_eq!(point(&bar, [0.; 3]), Class::Unknown(Reason::Boundary));
    assert_eq!(point(&bar, [-0.1, -0.1, 0.]), Class::Air);
    assert_eq!(point(&bar, [2.5, 1., 0.]), Class::Air);
    assert_eq!(
        class(
            &bar,
            Bounds {
                min: [1.48, 1.98, -0.1],
                max: [1.52, 2.02, 0.1]
            }
        ),
        Class::Solid
    );
    assert_eq!(point(&bar, [3.1, 4., 0.]), Class::Air);
    let rotated = remount(
        &bar,
        [
            0., 0., 1., 0., 0., 1., 0., 0., -1., 0., 0., 0., 0., 0., 0., 1.,
        ],
    )
    .unwrap();
    assert_eq!(point(&rotated, [0., 2., 1.5]), Class::Solid);
    assert_eq!(point(&rotated, [1.1, 2., 1.5]), Class::Air);
}

fn slab() -> ProfileSlab {
    ProfileSlab {
        z: [0., 1.],
        radius: SlabRadius::Linear {
            low: 0.2,
            high: 0.2,
        },
        component: Component::Cutter,
    }
}

#[test]
fn whole_station_can_miss_a_validated_disconnected_mesh_inside_its_global_box() {
    let parts = [
        ([-2., -10., -3.], [-0.5, -2., 3.]),
        ([-2., 0., -3.], [1., 1., 3.]),
        ([-2., 3., -3.], [-0.5, 10., 3.]),
    ];
    let stock = planning::mesh_blank(&source(&parts), settings(0.25)).unwrap();
    let prefix = stock.proof().unwrap();
    let policy = Policy {
        cutter_gap: 0.4,
        body_gap: 0.4,
        allow_retrace: false,
    };
    let travel = |y0, y1| Stroke {
        profile: Profile::from_slabs(&[slab()], 0.).unwrap(),
        from: Pose {
            tip: [0., y0, 0.],
            axis: [1., 0., 0.],
        },
        end: [0., y1, 0.],
        error: 0.,
        cutting: false,
    };
    for (a, b) in [(-8., -8.), (-8., -4.), (5., 8.)] {
        assert_eq!(
            prefix.check(&travel(a, b), policy, &mut budget()).unwrap(),
            Clearance::Clear
        );
    }
    assert_ne!(
        prefix
            .check(&travel(-4., 5.), policy, &mut budget())
            .unwrap(),
        Clearance::Clear
    );
}

#[test]
fn oblique_transfer_uses_exact_predecessor_and_preserves_repeated_remounts() {
    let cfg = settings(0.5);
    let stock = planning::mesh_blank(&blank(true), cfg).unwrap();
    let box_shape = StockShape::Box {
        min: [0.; 3],
        max: [4.; 3],
    };
    let pose = Pose {
        tip: [1.5, 1.5, 1.],
        axis: [0., 0., 1.],
    };
    let movement = PoseMove {
        from: pose,
        to: pose,
        rapid: false,
        tool: Some(1),
        op: None,
        line: 1,
        t0: 0.,
        t1: 1.,
    };
    let profiles = BTreeMap::from([(1, vec![slab()])]);
    let run = |inset| {
        planning::sweep_prepared_with_cutting_inset(
            &[movement],
            box_shape,
            &profiles,
            cfg,
            &stock,
            inset,
        )
        .unwrap()
        .stock
    };
    let after = run(Some(0.));
    let mount = [
        0.8, 0., 0.6, 1.5, 0., 1., 0., 1.5, -0.6, 0., 0.8, MIDDLE[2], 0., 0., 0., 1.,
    ];
    let incoming = |s: &planning::PlanningStock| {
        StockSource::Transferred(s.simulation_transfer(mount).unwrap()).proof()
    };
    assert!(incoming(&run(None)).is_none());
    let before = incoming(&stock).unwrap();
    let cut = incoming(&after).unwrap();
    assert_ne!(before.fingerprint(), cut.fingerprint());
    assert_eq!(point(&before, [0.; 3]), Class::Solid);
    assert_eq!(point(&cut, [0.; 3]), Class::Air);
    assert_eq!(point(&cut, [0., 0.4, 0.]), Class::Solid);
    assert_eq!(point(&before, [0., 0., 0.5]), Class::Air);
    assert_eq!(
        point(&incoming(&run(Some(0.25))).unwrap(), [0.; 3]),
        Class::Unknown(Reason::Boundary)
    );
    let mut shift = ID;
    shift[7] = 0.4;
    let (carried, _) = sweep_input(
        ReplayInput::Poses(&[], &BTreeMap::new()),
        StockSource::Transferred(after.simulation_transfer(mount).unwrap()),
        cfg,
        &NEVER_CANCELED,
    )
    .unwrap();
    let second =
        StockSource::Transferred(super::super::StockTransfer::new(&carried, shift).unwrap())
            .proof()
            .unwrap();
    assert_eq!(second.seed_depth(), 2);
    assert_eq!(point(&second, [0.; 3]), Class::Solid);
    assert_eq!(point(&second, [0., -0.4, 0.]), Class::Air);
}

#[test]
fn residual_skew_cannot_shrink_a_large_offset_remount() {
    let origin = 1e9;
    let initial = shape(StockShape::Box {
        min: [origin, -1., -1.],
        max: [origin + 1., 1., 1.],
    })
    .unwrap();
    let mut map = ID;
    map[0] = 1. - 4e-10;
    let mounted = remount(&initial, map).unwrap();
    // Transposing this almost rigid matrix would drop the point.
    assert!(mounted.bounds().max[0] > origin + 1.3);
    assert_eq!(point(&mounted, [origin + 1.2, 0., 0.]), Class::Solid);
    assert_eq!(point(&mounted, [origin + 0.2, 0., 0.]), Class::Air);
    for bad in [-1., 0., 1.01, f64::NAN] {
        map[0] = bad;
        assert!(remount(&initial, map).is_none());
    }
    let mut next = initial;
    for _ in 0..32 {
        next = remount(&next, ID).unwrap();
    }
    assert!(remount(&next, ID).is_none());
}

#[test]
fn mount_error_requires_a_common_witness_and_never_launders_incomplete_history() {
    let mut initial = mesh(&blank(true)).unwrap();
    let good = remount_with_error(&initial, ID, 1. / 128.).unwrap();
    let wide = remount_with_error(&initial, ID, 1. / 16.).unwrap();
    assert_ne!(wide.fingerprint(), good.fingerprint());
    assert_eq!(good.uncertainty(), Some(1. / 128.));
    assert_eq!(wide.uncertainty(), Some(1. / 16.));
    let mut request = Request::point(MIDDLE);
    request.source_precision_mm = Some(1. / 128.);
    let result = measure(Ok(&wide), request, &mut budget()).unwrap();
    assert_eq!(result.any, Presence::Unknown);
    assert_eq!(result.source_met, Some(false));
    assert_eq!(point(&good, MIDDLE), Class::Solid);
    assert_eq!(point(&wide, MIDDLE), Class::Unknown(Reason::Boundary));
    assert_eq!(point(&wide, [1.5, 1.5, 1.5]), Class::Air);
    for x in [-0.01, f64::NAN, f64::INFINITY] {
        assert!(remount_with_error(&initial, ID, x).is_none());
    }
    let stroke = Stroke {
        profile: Profile::from_slabs(&[slab()], 0.).unwrap(),
        from: Pose {
            tip: [0.; 3],
            axis: [0., 0., 1.],
        },
        end: [1.; 3],
        error: 0.,
        cutting: true,
    };
    assert!(
        initial
            .push(stroke, &mut Budget::new(0, 1024, &|| false))
            .is_err()
    );
    assert!(remount(&initial, ID).is_none());
}

#[test]
fn exact_assembly_history_is_independent_of_audit_reuse_and_raw_pose_sampling() {
    use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
    let blank = StockShape::Box {
        min: UNIT.0,
        max: UNIT.1,
    };
    let settings = settings(0.25);
    let original = planning::sweep(&[], blank, &BTreeMap::new(), settings, None)
        .unwrap()
        .stock;
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 0.4 }, 2.).unwrap(),
        AssemblyGeometry {
            stickout: 3.,
            shank_diameter: 0.4,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let top = Pose {
        tip: [0.5, 0.5, 1.25],
        axis: [0., 0., 1.],
    };
    let end = Pose {
        tip: [0.5, 0.5, -0.25],
        ..top
    };
    let plunge = PoseMove {
        from: top,
        to: end,
        rapid: false,
        tool: Some(1),
        op: None,
        line: 1,
        t0: 0.,
        t1: 1.,
    };
    // Suppress the duplicate ray solve on the return leg only.
    let back = PoseMove {
        from: end,
        to: top,
        rapid: true,
        tool: None,
        line: 2,
        t0: 1.,
        t1: 2.,
        ..plunge
    };
    let run = |prepared, audited, error| {
        planning::sweep_assembly(
            &[plunge, back],
            blank,
            &assembly,
            settings,
            &original,
            error,
            prepared,
            None,
            audited,
        )
        .unwrap()
    };
    let sparse = run(true, None, Some([0.; 2]));
    let dense = run(false, None, Some([0.; 2]));
    let warm = run(true, Some(&sparse.stock), Some([0.; 2]));
    assert!(warm.adopted > 0);
    let expected = dense.stock.proof().unwrap().fingerprint().unwrap();
    for stock in [&sparse.stock, &warm.stock] {
        let proof = stock.proof().unwrap();
        assert_eq!(proof.fingerprint(), Some(expected));
        assert_eq!(point(proof, [0.5; 3]), Class::Air);
        assert_eq!(point(proof, [0.1; 3]), Class::Solid);
    }
    let wear = run(true, Some(&sparse.stock), None);
    assert!(wear.stock.proof().is_none());
    let tools = BTreeMap::from([(1, Tool::from_assembly(1, &assembly))]);
    let raw = [
        plunge,
        PoseMove {
            tool: Some(1),
            ..back
        },
    ];
    let (swept, _) = sweep_input(
        ReplayInput::Poses(&raw, &tools),
        StockSource::Shape(blank),
        settings,
        &NEVER_CANCELED,
    )
    .unwrap();
    let proof = swept.proof().unwrap();
    // A numbered raw tool carries its own gauge and tool identity. It
    // cannot inherit an exact-return certificate from an anonymous
    // assembly even when both swept the same commanded volume.
    assert_ne!(proof.fingerprint().unwrap(), expected);
    let planned = dense.stock.proof().unwrap();
    assert_eq!(proof.uncertainty(), planned.uncertainty());
    for i in 0..=20 {
        let p = [f64::from(i) / 20., 0.5, 0.5];
        assert_eq!(point(proof, p), point(planned, p), "{p:?}");
    }
    let mut retained = BTreeMap::new();
    proof.visit_shared_allocations(&mut |id, n| retained.insert(id, n).is_none());
    assert!((1..32 << 20).contains(&retained.values().sum::<usize>()));
    let other = remount(proof, ID).unwrap();
    let center = Bounds::point([0.5; 3]);
    assert_eq!(
        other.classify_seed(center, &mut budget()).unwrap(),
        Class::Solid
    );
    assert_eq!(class(&other, center), Class::Air);
}

#[test]
fn every_closed_box_on_a_sheared_lattice_agrees_with_interval_elimination() {
    // Eliminate x, y from 0 <= x-z, y-2z, z <= 1. A single feasible z
    // proves intersection, including an edge or a point with zero volume.
    let (mut v, f) = boxes(&[UNIT]);
    for p in &mut v {
        p[0] += p[2];
        p[1] += 2. * p[2];
    }
    let stock = mesh(&PartMesh::new(v, f).unwrap()).unwrap();
    let intervals = |n: i32| (0..=n).flat_map(move |lo| (lo..=n).map(move |hi| (lo, hi)));
    let mut tested = 0;
    for (x0, x1) in intervals(4) {
        for (y0, y1) in intervals(6) {
            for (z0, z1) in intervals(2) {
                // Integer coordinates are half-mm units. Double both
                // sides of the feasibility condition to avoid division.
                let low = (2 * z0).max(2 * (x0 - 2)).max(y0 - 2);
                let high = (2 * z1).min(2 * x1).min(y1);
                let expected = if low > high {
                    Class::Air
                } else if z0 > 0
                    && z1 < 2
                    && x0 > z1
                    && x1 < 2 + z0
                    && y0 > 2 * z1
                    && y1 < 2 + 2 * z0
                {
                    Class::Solid
                } else {
                    Class::Unknown(Reason::Boundary)
                };
                let b = Bounds {
                    min: [x0, y0, z0].map(|i| f64::from(i) / 2.),
                    max: [x1, y1, z1].map(|i| f64::from(i) / 2.),
                };
                assert_eq!(class(&stock, b), expected, "{b:?}");
                tested += 1;
            }
        }
    }
    assert_eq!(tested, 2520);
}

#[test]
fn one_ulp_across_a_facet_survives_axis_sign_winding_and_scale_changes() {
    let permutations = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for scale in [1. / 64., 1., 65536.] {
        let base = scale * 1024.;
        let wall = base + scale;
        for axes in permutations {
            for mask in 0..8 {
                let map = |p: Point| {
                    std::array::from_fn(|i| {
                        if mask & (1 << i) != 0 {
                            -p[axes[i]]
                        } else {
                            p[axes[i]]
                        }
                    })
                };
                let (mut v, mut f) = boxes(&[UNIT]);
                for p in &mut v {
                    // u=x-z and v=y are independent of this winding.
                    *p = map([
                        base + (p[0] + p[2]) * scale,
                        base + p[1] * scale,
                        base + p[2] * scale,
                    ]);
                }
                for (i, t) in f.iter_mut().enumerate() {
                    let order = permutations[(i + mask) % 6];
                    *t = order.map(|j| t[j]);
                }
                let proof = mesh(&PartMesh::new(v, f).unwrap()).unwrap();
                let on = wall + scale / 2.;
                for (x, expect) in [
                    (on.next_down(), Class::Solid),
                    (on, Class::Unknown(Reason::Boundary)),
                    (on.next_up(), Class::Air),
                ] {
                    let p = map([x, base + scale / 2., base + scale / 2.]);
                    assert_eq!(point(&proof, p), expect, "{axes:?} {mask} {p:?}");
                }
            }
        }
    }
}

#[test]
fn original_triangle_binding_charges_storage_releases_failures_and_retries_after_a_stop() {
    let (points, mut faces) = boxes(&[UNIT]);
    let mut full = budget();
    let proof = triangles_until(&points, &faces, &mut full)
        .unwrap()
        .unwrap();
    let mut charged = 0;
    proof.visit_shared_allocations(&mut |_, size| {
        charged += size;
        true
    });
    assert_eq!(charged, full.stats().bytes);
    assert!(full.stats().peak_bytes > charged);
    assert_eq!(point(&proof, [0.5; 3]), Class::Solid);
    for (work, bytes, expected) in [
        (1_000_000, charged - 1, Reason::Memory),
        (1_000_000, full.stats().peak_bytes - 1, Reason::Memory),
        (20, 32 << 20, Reason::Work),
    ] {
        let mut short = Budget::new(work, bytes, &|| false);
        assert_eq!(
            triangles_until(&points, &faces, &mut short).unwrap_err(),
            Stop::Unknown(expected)
        );
        assert_eq!(short.stats().bytes, 0);
    }
    let count = Cell::new(0);
    let stop = || {
        count.set(count.get() + 1);
        count.get() == 9
    };
    let mut interrupted = Budget::new(1_000_000, 32 << 20, &stop);
    assert_eq!(
        triangles_until(&points, &faces, &mut interrupted).unwrap_err(),
        Stop::Canceled
    );
    assert_eq!(interrupted.stats().bytes, 0);
    assert_eq!(
        triangles_until(&points, &faces, &mut budget())
            .unwrap()
            .unwrap()
            .fingerprint(),
        proof.fingerprint()
    );
    faces[0][0] = 99;
    let mut invalid = budget();
    assert!(
        triangles_until(&points, &faces, &mut invalid)
            .unwrap()
            .is_none()
    );
    assert_eq!(invalid.stats().bytes, 0);
}

#[test]
fn a_rotating_ball_retains_the_directed_axis_law_across_a_transfer() {
    let ball = Tool::from_shape(
        1,
        chipwise_cutter::CutterShape::Ball { diameter: 2. },
        3.,
        4.,
        2.,
        &[],
    )
    .unwrap();
    let tools = BTreeMap::from([(1, ball)]);
    let blank = StockShape::Box {
        min: [-2.; 3],
        max: [2.; 3],
    };
    let turn = |x| {
        let span = PoseMove {
            from: Pose {
                tip: [0.; 3],
                axis: [0., 0., 1.],
            },
            to: Pose {
                tip: [0.; 3],
                axis: [x, 0., 0.],
            },
            rapid: false,
            tool: Some(1),
            op: None,
            line: 1,
            t0: 0.,
            t1: 1.,
        };
        let (stock, _) = sweep_input(
            ReplayInput::Poses(&[span], &tools),
            StockSource::Shape(blank),
            settings(0.5),
            &NEVER_CANCELED,
        )
        .unwrap();
        StockSource::Transferred(super::super::StockTransfer::new(&stock, ID).unwrap())
            .proof()
            .unwrap()
    };
    let right = turn(1.);
    let left = turn(-1.);
    assert_ne!(right.fingerprint(), left.fingerprint());
    // At the +X endpoint, the sphere covers this point strictly. A
    // rotation toward -X cannot cover it, even with the rest of the shaft.
    let point_on_right = [1.05, 0., 0.45];
    assert_eq!(point(&right, point_on_right), Class::Air);
    assert_ne!(point(&left, point_on_right), Class::Air);
}

#[test]
fn inclined_cylinder_support_preserves_the_actual_end_clearance() {
    // The cylinder axis and a tangent are the two integer vectors
    // (3,4,0), (4,-3,0), each length 5. The height and radius are 5,10.
    let end = [3., 4., 0.];
    for (u, expected) in [
        ([3., 4., 0.], 25.),
        ([-3., -4., 0.], 0.),
        ([7., 1., 0.], 75.),
        ([-7., -1., 0.], 50.),
        ([0., 0., 1.], 10.),
    ] {
        let upper = interval::support([0.; 3], end, 10., u).unwrap();
        assert!(
            upper >= expected && upper < expected + 1e-10,
            "{u:?}: {upper}"
        );
    }
    assert!(interval::support([0.; 3], end, 10., [f64::NAN; 3]).is_none());
    let bar = shape(StockShape::Cylinder {
        start: [0.; 3],
        end,
        radius: 10.,
    })
    .unwrap();
    let clear = |required: f64, gap: f64, error: f64| {
        let policy = Policy {
            cutter_gap: required,
            body_gap: required,
            allow_retrace: false,
        };
        let x = 3. + 0.6 * gap;
        let y = 4. + 0.8 * gap;
        let leg = Stroke {
            profile: Profile::from_slabs(&[slab()], 0.).unwrap(),
            from: Pose {
                tip: [x, y, -1.],
                axis: [0.6, 0.8, 0.],
            },
            end: [x, y, 1.],
            cutting: false,
            error,
        };
        bar.check(&leg, policy, &mut budget()).unwrap() == Clearance::Clear
    };
    assert!(clear(0.4, 0.4 + 1e-8, 0.));
    // Exact 3/4,1 displacement lies exactly 1.25 from the cap.
    assert!(!clear(1.25, 1.25, 0.));
    assert!(!clear(0.4, 0.4 - 1e-8, 0.));
    assert!(!clear(0.4, 0.4 + 1e-8, 2e-8));
}
