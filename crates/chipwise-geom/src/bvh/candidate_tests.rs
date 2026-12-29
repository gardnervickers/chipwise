use super::*;
use crate::{MeshBuildOptions, Vec3};

struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn point(&mut self, scale: f64) -> Point3 {
        Point3::from_array(std::array::from_fn(|_| (2.0 * self.unit() - 1.0) * scale))
    }
}

// Original candidate predicate. Call the exact slabs directly and construct
// the outward-rounded endpoint box independently of SegmentBounds.
fn reference_segment(a: Point3, b: Point3, radius: f64, triangle: &Aabb3) -> bool {
    let direction = b - a;
    let margin = Vec3::splat(radius) + direction.abs() * f64::EPSILON;
    let limit = Vec3::splat(f64::MAX);
    let coarse = Aabb3 {
        min: (a.min(b) - radius).map(f64::next_down).max(-limit),
        max: (a.max(b) + radius).map(f64::next_up).min(limit),
    };
    coarse.intersects(triangle)
        && primitive::slabs(triangle.min, triangle.max, a, direction, 1.0, margin)
}

fn reference_candidates(bvh: &Bvh<'_>, overlaps: impl Fn(&Aabb3) -> bool) -> Vec<u32> {
    let mut hits: Vec<_> = bvh
        .data
        .primitives
        .iter()
        .filter(|p| overlaps(&p.bounds))
        .map(|p| p.triangle)
        .collect();
    hits.sort_unstable();
    hits
}

fn mesh(rng: &mut Rng, scale: f64) -> TriMesh {
    let mut points = vec![
        Point3::splat(-scale),
        Point3::splat(scale),
        Point3::new(-scale, scale, -scale),
    ];
    for i in 1..223 {
        let center = rng.point(scale);
        let extent = if i % 7 == 0 { scale } else { 0.04 * scale };
        points.extend((0..3).map(|_| center + rng.point(extent)));
    }
    let triangles: Vec<_> = (0..points.len() as u32)
        .step_by(3)
        .map(|i| [i, i + 1, i + 2])
        .collect();
    TriMesh::new(
        points,
        triangles.clone(),
        vec![FaceId(0); triangles.len()],
        vec![crate::FaceInfo {
            id: FaceId(0),
            hint: crate::SurfaceHint::Freeform,
        }],
        MeshBuildOptions {
            drop_degenerate: false,
            weld_tolerance_mm: None,
        },
    )
    .unwrap()
}

#[test]
fn candidate_paths_match_original_exact_scan() {
    let mut rng = Rng(0x28b1_bbf9_a528_8d70);
    let mut actual = Vec::new();
    for scale in [1e-9_f64, 1.0, 1e6, 1e100] {
        for mesh_index in 0..8 {
            let mesh = mesh(&mut rng, scale);
            let bvh = Bvh::with_leaf_size(&mesh, [4, 7, 8, 13][mesh_index % 4]).unwrap();
            for i in 0..120 {
                let bounds = bvh.data.primitives[i % 223].bounds;
                let axis = i / 5 % 3;
                let mut a = rng.point(scale * 1.4);
                let mut b = rng.point(scale * 1.4);
                match i % 5 {
                    0 => {
                        let end = b[axis];
                        b = a;
                        b[axis] = end;
                    }
                    1 => {
                        let side = (axis + 1) % 3;
                        let end = b[axis];
                        b = a;
                        b[axis] = end;
                        b[side] = a[side].next_up();
                    }
                    2 => {
                        a = bounds.center();
                        a[axis] = match i / 5 % 4 {
                            0 => bounds.min[axis].next_down(),
                            1 => bounds.min[axis],
                            2 => bounds.max[axis],
                            _ => bounds.max[axis].next_up(),
                        };
                        b = a;
                    }
                    3 => {}
                    _ => b = a,
                }
                let radius = match i / 5 % 7 {
                    0 => 0.0,
                    1 => f64::from_bits(1),
                    2 => scale * 1e-12,
                    3 => scale * 0.15,
                    4 => scale * rng.unit(),
                    5 => 32.0 * scale,
                    _ => f64::MAX,
                };
                let expected = reference_candidates(&bvh, |p| reference_segment(a, b, radius, p));
                for simd in [false, true] {
                    bvh.triangles_near_segment_cylinder_with_simd(a, b, radius, &mut actual, simd)
                        .unwrap();
                    assert_eq!(
                        actual, expected,
                        "scale {scale} mesh {mesh_index} query {i}, SIMD {simd}: {a:?} .. {b:?}, r={radius}"
                    );
                }
                let mut clip = bounds;
                match i % 7 {
                    0 => {
                        clip.min[axis] = bounds.max[axis].next_up();
                        clip.max[axis] = clip.min[axis];
                    }
                    1 => {
                        clip.max[axis] = bounds.min[axis].next_down();
                        clip.min[axis] = clip.max[axis];
                    }
                    2 => clip.min[axis] = bounds.max[axis],
                    3 => clip.min[axis] = bounds.max[axis].next_down(),
                    4 => {
                        clip = Aabb3 {
                            min: Vec3::ONE,
                            max: Vec3::ZERO,
                        }
                    }
                    5 => {
                        clip = Aabb3 {
                            min: Vec3::splat(0.8 * scale),
                            max: Vec3::splat(scale),
                        }
                    }
                    _ => {
                        clip.min = clip.min.min(a).min(b);
                        clip.max = clip.max.max(a).max(b);
                    }
                }
                let boxed = reference_candidates(&bvh, |p| clip.intersects(p));
                assert_eq!(bvh.any_triangle_in_aabb(&clip).unwrap(), !boxed.is_empty());
                for simd in [false, true] {
                    bvh.triangles_in_aabb_with_simd(&clip, &mut actual, simd)
                        .unwrap();
                    assert_eq!(actual, boxed);
                }
                let restricted = reference_candidates(&bvh, |p| {
                    clip.intersects(p) && reference_segment(a, b, radius, p)
                });
                bvh.triangles_near_segment_in_aabb(a, b, radius, &clip, &mut actual)
                    .unwrap();
                assert_eq!(
                    actual, restricted,
                    "clipped scale {scale} mesh {mesh_index} query {i}"
                );
            }
            // A long primitive intersects these two disjoint boxes.
            let a = Vec3::splat(-0.75 * scale);
            let clip = Aabb3 {
                min: Vec3::splat(0.75 * scale),
                max: Vec3::splat(scale),
            };
            bvh.triangles_near_segment_in_aabb(a, a, 0.0, &clip, &mut actual)
                .unwrap();
            assert!(actual.contains(&0));
            assert_eq!(
                actual,
                reference_candidates(&bvh, |p| clip.intersects(p)
                    && reference_segment(a, a, 0.0, p))
            );
        }
    }
}

#[test]
fn candidate_sort_matches_standard_sort_for_dense_and_sparse_ids() {
    for size in [0, 1, 127, 128, 129, 511, 1024] {
        for stride in [1, 43, 281, 1_000_003] {
            let mut ids: Vec<_> = (0..size)
                .map(|i| u32::MAX - (i * 997 % size) * stride)
                .collect();
            let mut expected = ids.clone();
            expected.sort_unstable();
            packet::sort_candidates(&mut ids);
            assert_eq!(ids, expected, "size {size}, stride {stride}");
        }
    }
}

#[test]
fn rounded_boxes_keep_contacts_and_prune_corners_across_scales() {
    let mut rng = Rng(0xf6f1_ab14_0d92_191b);
    let mut hits = Vec::new();
    for scale in [1e-9_f64, 1.0, 1e6, 1e100] {
        let mesh = mesh(&mut rng, scale);
        let bvh = Bvh::with_leaf_size(&mesh, 7).unwrap();
        for i in 0..80 {
            let origin = rng.point(scale);
            let end = if i % 2 == 0 { origin } else { rng.point(scale) };
            let core = Aabb3::from_points([origin, end]);
            let radius = scale * (0.2 + rng.unit());
            let clip = Aabb3::from_points([rng.point(scale), rng.point(scale)]);
            bvh.triangles_near_box_in_aabb(&core, radius, &clip, &mut hits)
                .unwrap();
            // Direct triangle scan. The closest coordinate of each box
            // is obtained by successive clamping on that axis.
            let expected: Vec<_> = (0..mesh.triangles().len() as u32)
                .filter(|&id| {
                    let tri = Aabb3::from_points(mesh.triangle(id).unwrap());
                    let p = core.min.clamp(tri.min, tri.max);
                    let q = p.clamp(core.min, core.max);
                    clip.intersects(&tri) && p.distance(q) <= radius
                })
                .collect();
            assert_eq!(hits, expected, "scale {scale}, query {i}");
        }
    }
}

#[test]
fn rounded_box_keeps_a_translated_diagonal_touch_and_rejects_invalid_inputs() {
    let mesh = mesh(&mut Rng(71), 1.0);
    let bvh = Bvh::new(&mesh);
    let clip = mesh.bounds();
    // The first triangle spans [-1,1] on every axis. Distance to its
    // box is exactly five, even though this point lies outside the crop.
    let core = Aabb3::from_points([Point3::new(4.0, 5.0, 0.0)]);
    let mut hits = Vec::new();
    for radius in [5.0, 5.0_f64.next_up(), f64::MAX] {
        bvh.triangles_near_box_in_aabb(&core, radius, &clip, &mut hits)
            .unwrap();
        assert_eq!(hits.first(), Some(&0));
    }
    bvh.triangles_near_box_in_aabb(&core, 4.99, &clip, &mut hits)
        .unwrap();
    assert!(!hits.contains(&0));
    bvh.triangles_near_box_in_aabb(&Aabb3::empty(), 1.0, &clip, &mut hits)
        .unwrap();
    assert!(hits.is_empty());
    for radius in [-1.0, f64::INFINITY] {
        assert!(
            bvh.triangles_near_box_in_aabb(&core, radius, &clip, &mut hits)
                .is_err()
        );
    }
}
