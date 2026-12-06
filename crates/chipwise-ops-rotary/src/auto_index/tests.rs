use std::collections::BTreeSet;

use chipwise_camcheck::case::Fixture;
use chipwise_camcore::select::Target;
use chipwise_cutter::{AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{FaceInfo, MeshBuildOptions, SurfaceHint, Vec3};
use chipwise_kinematics::profiles;
use chipwise_tools::{Holder, HolderSegment};
use serde_json::json;

use crate::indexed;

use super::*;

const FLOOR_AXES: [Unit3; 5] = [Unit3::Z, Unit3::X, Unit3::Y, Unit3::NEG_X, Unit3::NEG_Y];
const BASELINE: &str =
    include_str!("../../../../cam/acceptance/metrics/access/auto-index.fast.baseline.json");

fn pocketed_block() -> TriMesh {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    let mut face_of = Vec::new();
    let quad = |corners: [u32; 4], id: u32, normal, offset_mm| {
        let [a, b, c, d] = corners;
        (
            [[a, b, c], [a, c, d]],
            FaceInfo {
                id: FaceId(id),
                hint: SurfaceHint::Plane { normal, offset_mm },
            },
        )
    };
    let mut push = |(tris, face): ([[u32; 3]; 2], FaceInfo)| {
        triangles.extend(tris);
        face_of.extend([face.id; 2]);
        faces.push(face);
    };
    for (side, normal) in FLOOR_AXES.into_iter().chain([Unit3::NEG_Z]).enumerate() {
        let index = side as u32;
        let start = vertices.len() as u32;
        let (u, v) = normal.any_orthonormal_pair();
        let rings = if side < 5 {
            &[(20.0, 20.0), (7.0, 20.0), (7.0, 17.0)][..]
        } else {
            &[(20.0, 20.0)][..]
        };
        for &(radius, height) in rings {
            vertices.extend(
                [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| {
                    u.get() * (x * radius) + v.get() * (y * radius) + normal.get() * height
                }),
            );
        }
        if side == 5 {
            push(quad(
                [start, start + 1, start + 2, start + 3],
                index,
                normal,
                20.0,
            ));
            continue;
        }
        for edge in 0..4 {
            let next = (edge + 1) % 4;
            push(quad(
                [
                    start + edge,
                    start + next,
                    start + 4 + next,
                    start + 4 + edge,
                ],
                6 + index * 8 + edge,
                normal,
                20.0,
            ));
            let first = vertices[(start + 4 + edge) as usize];
            let second = vertices[(start + 4 + next) as usize];
            let inward = Unit3::new((second - first).cross(-normal.get())).unwrap();
            push(quad(
                [
                    start + 4 + edge,
                    start + 4 + next,
                    start + 8 + next,
                    start + 8 + edge,
                ],
                6 + index * 8 + edge + 4,
                inward,
                inward.get().dot(first),
            ));
        }
        push(quad(
            [start + 8, start + 9, start + 10, start + 11],
            index,
            normal,
            17.0,
        ));
    }
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions {
            weld_tolerance_mm: Some(0.0),
            drop_degenerate: false,
        },
    )
    .unwrap()
}

fn assembly(holder: Option<&Holder>) -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 0.5 }, 2.0).unwrap(),
        AssemblyGeometry {
            stickout: 4.0,
            shank_diameter: 0.5,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        holder,
    )
    .unwrap()
}

fn select_faces(ids: impl IntoIterator<Item = u32>) -> Selection {
    Selection {
        target: Target::Faces(ids.into_iter().map(FaceId).collect()),
        ..Selection::default()
    }
}

fn options() -> AutoIndexOptions {
    AutoIndexOptions {
        allowed_normal_angle_rad: 8.0_f64.to_radians(),
        angular_resolution_rad: 15.0_f64.to_radians(),
        sample_spacing_mm: 7.0,
        ..AutoIndexOptions::default()
    }
}

fn scene(part: &TriMesh) -> ClearanceScene<'_> {
    let mut scene = ClearanceScene::new();
    scene
        .add_part("five-face pocket block", part, 0.0, 0.0)
        .unwrap();
    scene
}

#[test]
fn five_pockets_cover_only_normals_reachable_by_each_profile() {
    let part = pocketed_block();
    assert!(
        part.edge_adjacency()
            .iter()
            .all(|edge| edge.uses.len() == 2)
    );
    let assembly = assembly(None);
    let scene = scene(&part);
    let setup = Setup::default();
    let selection = select_faces(0..5);
    let options = options();
    let mut actual = Vec::new();
    for (profile, expected) in [
        ("xyz", &[0][..]),
        ("xyza-table", &[0, 2, 4][..]),
        ("xyzac-table-table", &[0, 1, 2, 3, 4][..]),
        ("xyzbc-head-table", &[0, 1, 2, 3, 4][..]),
        ("xyzbc-head-head", &[0, 1, 2, 3, 4][..]),
        ("xyzac-tight", &[0][..]),
    ] {
        let machine = profiles::named(profile).unwrap();
        let report = suggest(
            &part, &scene, &assembly, &machine, &setup, &selection, &options,
        )
        .unwrap();
        eprintln!(
            "{profile}: {:.1}% coverage, {} suggestions, {} cells tested, {} pruned, {} exact queries, {:.2} ms map, {:.2} ms total",
            report.covered_fraction * 100.0,
            report.suggestions.len(),
            report.work.cells_tested,
            report.work.cells_pruned,
            report.work.exact_queries,
            report.timings.map_ms,
            report.timings.total_ms,
        );
        assert_eq!(report.suggestions.len(), expected.len(), "{profile}");
        assert!(
            report.covered_fraction >= 0.75 * expected.len() as f64 / 5.0,
            "{profile} {report:?}",
        );
        let mut found = BTreeSet::new();
        let mut near = [0.0; 6];
        for suggestion in &report.suggestions {
            let Orientation::ToolAxis { axis, .. } = suggestion.orientation else {
                panic!("a fixed-axis suggestion must return a tool axis");
            };
            let axis = Unit3::new(Vec3::from_array(axis)).unwrap();
            let matched = FLOOR_AXES
                .iter()
                .position(|normal| axis.angle_to(normal) < 1e-9)
                .unwrap();
            assert_eq!(suggestion.faces, vec![FaceId(matched as u32)]);
            found.insert(matched);
            let checked =
                indexed::resolve(&machine, &setup, Some(suggestion.orientation), near).unwrap();
            assert_eq!(checked.joints, suggestion.index.joints);
            near = checked.joints;
        }
        assert_eq!(found.into_iter().collect::<Vec<_>>(), expected);
        for face in (0..5).filter(|face| !expected.contains(face)) {
            assert!(matches!(
                indexed::resolve(
                    &machine,
                    &setup,
                    Some(Orientation::ToolAxis {
                        axis: FLOOR_AXES[face].get().to_array(),
                        from: None,
                    }),
                    [0.0; 6],
                ),
                Err(IndexError::Unreachable { .. }),
            ));
            assert!(report.uncovered.iter().any(|entry| {
                entry.face == FaceId(face as u32)
                    && entry.area_mm2 == 196.0
                    && entry
                        .reasons
                        .iter()
                        .all(|area| area.reason == UncoveredReason::NoAdmissibleDirection)
            }));
        }
        if std::env::var("CHIPWISE_ENFORCE_PLAN_BUDGET").as_deref() == Ok("1") {
            assert!(report.timings.total_ms < 2_000.0, "{profile} {report:?}");
        }
        actual.push(json!({
            "profile": profile,
            "coveragePpm": (report.covered_fraction * 1e6).round() as u32,
            "coveredAreaMm2": report.covered_area_mm2,
            "uncoveredAreaMm2": report.uncovered_area_mm2,
            "axes": report.suggestions.iter().map(|suggestion| {
                suggestion.index.axis.get().to_array().map(|x| x.round() as i32)
            }).collect::<Vec<_>>(),
            "work": report.work,
        }));
    }
    let baseline: serde_json::Value = serde_json::from_str(BASELINE).unwrap();
    let actual = json!(actual);
    assert_eq!(
        actual,
        baseline,
        "{}",
        serde_json::to_string_pretty(&actual).unwrap()
    );
}

#[test]
fn capped_pocket_reports_no_certified_access() {
    let part = pocketed_block();
    let cap = Fixture::box_from_bounds(
        "pocket undercut ceiling",
        Point3::new(-7.0, -7.0, 17.5),
        Point3::new(7.0, 7.0, 20.0),
    )
    .unwrap();
    let mut scene = scene(&part);
    scene.add_part(&cap.name, &cap.mesh, 0.0, 0.0).unwrap();
    let report = suggest(
        &part,
        &scene,
        &assembly(None),
        &profiles::named("xyzac-table-table").unwrap(),
        &Setup::default(),
        &select_faces([0]),
        &options(),
    )
    .unwrap();
    assert!(report.suggestions.is_empty());
    assert_eq!(report.uncovered[0].face, FaceId(0));
    assert_eq!(report.uncovered[0].area_mm2, 196.0);
    assert_eq!(
        report.uncovered[0].reasons[0].reason,
        UncoveredReason::NoCertifiedAccess
    );
}

#[test]
fn fixture_blocks_holder_even_when_cutter_and_shank_fit() {
    let part = pocketed_block();
    let selection = select_faces([0]);
    let options = AutoIndexOptions {
        allowed_normal_angle_rad: 0.0,
        sample_spacing_mm: 100.0,
        ..options()
    };
    let tip = sample_selected(&part, &selection, options.sample_spacing_mm)
        .unwrap()
        .samples[0]
        .access
        .point;
    let stop = Fixture::box_from_bounds(
        "holder stop",
        tip + Vec3::new(1.3, -0.2, 4.5),
        tip + Vec3::new(1.9, 0.2, 5.2),
    )
    .unwrap();
    let mut scene = scene(&part);
    scene
        .add_mesh(&stop.name, ObstacleKind::Fixture, &stop.mesh, 0.0)
        .unwrap();
    let holder = Holder {
        segments: vec![HolderSegment {
            lower_diameter: 5.0,
            upper_diameter: 5.0,
            height: 3.0,
        }],
        ..Holder::default()
    };
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup::default();
    let full = suggest(
        &part,
        &scene,
        &assembly(Some(&holder)),
        &machine,
        &setup,
        &selection,
        &options,
    )
    .unwrap();
    let omitted = suggest(
        &part,
        &scene,
        &assembly(None),
        &machine,
        &setup,
        &selection,
        &options,
    )
    .unwrap();
    assert!(full.suggestions.is_empty());
    assert_eq!(
        full.uncovered[0].reasons[0].reason,
        UncoveredReason::NoCertifiedAccess
    );
    assert_eq!(omitted.suggestions.len(), 1);
    assert_eq!(omitted.covered_fraction, 1.0);
}

#[test]
fn mount_rotates_axes_and_area_ranking_is_thread_independent() {
    let part = pocketed_block();
    let scene = scene(&part);
    let assembly = assembly(None);
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup {
        work_from_part: [
            0.0, 0.0, -1.0, 2.0, 0.0, 1.0, 0.0, 3.0, 1.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 1.0,
        ],
        ..Setup::default()
    };
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                suggest(
                    &part,
                    &scene,
                    &assembly,
                    &machine,
                    &setup,
                    &select_faces(0..5),
                    &options(),
                )
                .unwrap()
            })
    };
    let serial = run(1);
    let parallel = run(4);
    assert_eq!(serial.work, parallel.work);
    assert_eq!(serial.uncovered, parallel.uncovered);
    assert_eq!(serial.covered_fraction, parallel.covered_fraction);
    assert_eq!(serial.suggestions.len(), 1);
    assert_eq!(parallel.suggestions.len(), 1);
    let first = &serial.suggestions[0];
    let second = &parallel.suggestions[0];
    assert_eq!(
        first.orientation,
        Orientation::ToolAxis {
            axis: [1.0, 0.0, 0.0],
            from: None,
        }
    );
    assert_eq!(first.orientation, second.orientation);
    assert_eq!(first.index.joints, second.index.joints);
    assert_eq!(first.index.frame, second.index.frame);
    assert_eq!(first.faces, vec![FaceId(1)]);
    assert_eq!(first.faces, second.faces);
}

#[test]
fn index_cap_and_minimum_gain_have_located_remainder() {
    let part = pocketed_block();
    let scene = scene(&part);
    let assembly = assembly(None);
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let selected = select_faces([0, 1]);
    let run = |options| {
        suggest(
            &part, &scene, &assembly, &machine, &setup, &selected, &options,
        )
        .unwrap()
    };
    let capped = run(AutoIndexOptions {
        max_indexes: 1,
        ..options()
    });
    assert_eq!(capped.suggestions.len(), 1);
    assert!(
        capped
            .uncovered
            .iter()
            .flat_map(|face| &face.reasons)
            .any(|reason| reason.reason == UncoveredReason::IndexLimit)
    );
    let below_minimum = run(AutoIndexOptions {
        min_gain_fraction: 0.4,
        additional_index_penalty_fraction: 0.2,
        ..options()
    });
    assert_eq!(below_minimum.suggestions.len(), 1);
    assert!(
        below_minimum
            .uncovered
            .iter()
            .flat_map(|face| &face.reasons)
            .any(|reason| reason.reason == UncoveredReason::BelowMinimumGain)
    );
}

#[test]
fn excessive_sampling_is_refused_at_the_affected_face() {
    let part = pocketed_block();
    let error = sample_selected(&part, &select_faces([0]), 1e-6)
        .err()
        .unwrap();
    assert!(matches!(
        error,
        AutoIndexError::SampleLimit { face: FaceId(0), location } if location.is_finite()
    ));
}

/// A prism along X with `sides` facets. Flat facets get their own planar
/// faces; otherwise the whole side is one freeform face.
fn prism(sides: u32, faceted: bool) -> TriMesh {
    let (radius, length) = (15.0, 30.0);
    let radial = |i: u32| {
        let theta = std::f64::consts::TAU * f64::from(i % sides) / f64::from(sides);
        Vec3::new(0.0, chipwise_trig::cos(theta), chipwise_trig::sin(theta))
    };
    let mut vertices = Vec::new();
    for x in [0.0, length] {
        vertices.extend((0..sides).map(|i| Vec3::new(x, 0.0, 0.0) + radius * radial(i)));
    }
    let (mut triangles, mut face_of, mut faces) = (Vec::new(), Vec::new(), Vec::new());
    let side_face = |i: u32| FaceId(if faceted { i } else { 0 });
    let (low_cap, high_cap) = (FaceId(sides), FaceId(sides + 1));
    for i in 0..sides {
        let j = (i + 1) % sides;
        triangles.extend([[i, sides + j, sides + i], [i, j, sides + j]]);
        face_of.extend([side_face(i); 2]);
        if faceted {
            let normal = Unit3::new(radial(i) + radial(j)).unwrap();
            faces.push(FaceInfo {
                id: side_face(i),
                hint: SurfaceHint::Plane {
                    normal,
                    offset_mm: normal.get().dot(radius * radial(i)),
                },
            });
        }
    }
    if !faceted {
        faces.push(FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        });
    }
    for i in 1..sides - 1 {
        triangles.extend([[0, i + 1, i], [sides, sides + i, sides + i + 1]]);
        face_of.extend([low_cap, high_cap]);
    }
    for (id, normal, offset_mm) in [(low_cap, Unit3::NEG_X, 0.0), (high_cap, Unit3::X, length)] {
        faces.push(FaceInfo {
            id,
            hint: SurfaceHint::Plane { normal, offset_mm },
        });
    }
    let mesh = TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap();
    assert!(mesh.is_closed());
    mesh
}

fn rotary_angle(visit: &IndexVisit) -> f64 {
    visit.index.joints[3]
}

#[test]
fn facets_go_whole_to_their_best_aligned_orientation_in_travel_order() {
    const SIDES: u32 = 10;
    let part = prism(SIDES, true);
    let machine = profiles::named("xyza-table").unwrap();
    let options = AutoIndexOptions {
        allowed_normal_angle_rad: 50.0_f64.to_radians(),
        angular_resolution_rad: 15.0_f64.to_radians(),
        sample_spacing_mm: 5.0,
        max_indexes: 6,
        tangent_contact: true,
        ..AutoIndexOptions::default()
    };
    let scene = scene(&part);
    let result = partition(
        &part,
        &scene,
        &assembly(None),
        &machine,
        &Setup::default(),
        &select_faces(0..SIDES),
        &options,
        &PartitionOptions::default(),
    )
    .unwrap();
    // Every facet belongs to exactly one visit, whole.
    let mut owner = std::collections::BTreeMap::new();
    for (at, visit) in result.visits.iter().enumerate() {
        assert!(visit.shared_faces.is_empty(), "{visit:?}");
        for &face in &visit.faces {
            assert!(
                owner.insert(face, at).is_none(),
                "face {face:?} assigned twice"
            );
        }
    }
    assert_eq!(owner.len(), SIDES as usize);
    // No other chosen orientation is better aligned with a facet than its owner.
    let normals: std::collections::BTreeMap<_, _> = part
        .faces()
        .iter()
        .filter_map(|face| match face.hint {
            SurfaceHint::Plane { normal, .. } => Some((face.id, normal)),
            _ => None,
        })
        .collect();
    for (face, &at) in &owner {
        let own = normals[face].angle_to(&result.visits[at].index.axis);
        assert!(own <= options.allowed_normal_angle_rad + 1e-9);
        for other in &result.visits {
            assert!(own <= normals[face].angle_to(&other.index.axis) + 1e-9);
        }
    }
    // The visits sweep the rotary one way, so travel is the span they cover.
    let angles: Vec<_> = result.visits.iter().map(rotary_angle).collect();
    assert!(
        angles.windows(2).all(|pair| pair[1] > pair[0])
            || angles.windows(2).all(|pair| pair[1] < pair[0]),
        "{angles:?}"
    );
    let span = (angles[angles.len() - 1] - angles[0]).abs() + angles[0].abs();
    assert!((result.rotary_travel_deg - span).abs() < 1e-9);
    assert!(result.rotary_travel_deg < 360.0);
    // The cover's own order and first-come assignment are no better on either count.
    let mut near = [0.0; 6];
    let mut greedy_travel = 0.0;
    let (mut greedy_angle, mut area) = (0.0, 0.0);
    for suggestion in &result.report.suggestions {
        let index = indexed::resolve(
            &machine,
            &Setup::default(),
            Some(suggestion.orientation),
            near,
        )
        .unwrap();
        greedy_travel += (index.joints[3] - near[3]).abs();
        near = index.joints;
        for face in &suggestion.faces {
            greedy_angle += normals[face].angle_to(&index.axis);
            area += 1.0;
        }
    }
    assert!(result.rotary_travel_deg <= greedy_travel + 1e-9);
    let assigned: f64 = result
        .visits
        .iter()
        .map(|visit| visit.mean_normal_angle_rad * visit.area_mm2)
        .sum::<f64>()
        / result
            .visits
            .iter()
            .map(|visit| visit.area_mm2)
            .sum::<f64>();
    assert!(assigned <= greedy_angle / area + 1e-9);
    eprintln!(
        "prism: {} visits at {angles:?}, travel {:.1}° (cover order {greedy_travel:.1}°), mean normal angle {:.2}° (first come {:.2}°)",
        result.visits.len(),
        result.rotary_travel_deg,
        assigned.to_degrees(),
        (greedy_angle / area).to_degrees(),
    );
}

#[test]
fn a_round_face_is_shared_in_contiguous_bands() {
    let part = prism(72, false);
    let machine = profiles::named("xyza-table").unwrap();
    let options = AutoIndexOptions {
        allowed_normal_angle_rad: 50.0_f64.to_radians(),
        angular_resolution_rad: 15.0_f64.to_radians(),
        sample_spacing_mm: 4.0,
        max_indexes: 6,
        tangent_contact: true,
        ..AutoIndexOptions::default()
    };
    let scene = scene(&part);
    let run = |contiguity| {
        partition(
            &part,
            &scene,
            &assembly(None),
            &machine,
            &Setup::default(),
            &select_faces([0]),
            &options,
            &PartitionOptions {
                contiguity,
                whole_face_fraction: 1.0,
                ..PartitionOptions::default()
            },
        )
        .unwrap()
    };
    let begin = std::time::Instant::now();
    let smooth = run(0.6);
    let elapsed = begin.elapsed();
    let independent = run(0.0);
    eprintln!(
        "bar: {} visits at {:?}, boundary {:.3} (independent {:.3}), {} samples, {} queries in the cover, {:.0} ms",
        smooth.visits.len(),
        smooth
            .visits
            .iter()
            .map(|visit| rotary_angle(visit).round())
            .collect::<Vec<_>>(),
        smooth.boundary_fraction,
        independent.boundary_fraction,
        smooth.report.work.surface_samples,
        smooth.report.work.exact_queries,
        elapsed.as_secs_f64() * 1e3,
    );
    // Balancing spreads the orientations instead of leaving the cover's
    // close pairs: no two visits are nearer than half the allowed angle.
    let mut angles: Vec<_> = smooth.visits.iter().map(rotary_angle).collect();
    angles.sort_by(f64::total_cmp);
    assert!(
        angles
            .windows(2)
            .all(|pair| pair[1] - pair[0] > 0.5 * options.allowed_normal_angle_rad.to_degrees()),
        "{angles:?}"
    );
    assert!(smooth.visits.len() <= smooth.report.suggestions.len());
    assert!(smooth.visits.len() >= 4);
    let shared: f64 = smooth
        .visits
        .iter()
        .map(|visit| {
            assert!(visit.faces.is_empty());
            assert_eq!(visit.shared_faces.len(), 1);
            visit.shared_faces[0].area_mm2
        })
        .sum();
    assert!((shared - smooth.report.covered_area_mm2).abs() < 1e-6 * shared);
    // A band boundary crosses few neighbour links, and weighting agreement
    // between neighbours never adds boundary.
    assert!(
        smooth.boundary_fraction < 0.15,
        "{}",
        smooth.boundary_fraction
    );
    assert!(smooth.boundary_fraction <= independent.boundary_fraction + 1e-12);
    for visit in &smooth.visits {
        assert!(visit.mean_normal_angle_rad < 0.6 * options.allowed_normal_angle_rad);
    }
}

#[test]
fn five_axis_visits_cover_each_pocket_once_with_no_more_travel_than_the_cover() {
    let part = pocketed_block();
    let machine = profiles::named("xyzac-table-table").unwrap();
    let setup = Setup::default();
    let scene = scene(&part);
    let result = partition(
        &part,
        &scene,
        &assembly(None),
        &machine,
        &setup,
        &select_faces(0..5),
        &options(),
        &PartitionOptions::default(),
    )
    .unwrap();
    let mut faces: Vec<_> = result
        .visits
        .iter()
        .flat_map(|visit| {
            assert!(visit.shared_faces.is_empty());
            assert!(visit.mean_normal_angle_rad < 1e-9);
            visit.faces.iter().copied()
        })
        .collect();
    faces.sort();
    assert_eq!(faces, (0..5).map(FaceId).collect::<Vec<_>>());
    let travel = |joints: [f64; 6], near: [f64; 6]| {
        (joints[3] - near[3]).abs() + (joints[5] - near[5]).abs()
    };
    let mut near = [0.0; 6];
    let mut cover = 0.0;
    for suggestion in &result.report.suggestions {
        let index = indexed::resolve(&machine, &setup, Some(suggestion.orientation), near).unwrap();
        cover += travel(index.joints, near);
        near = index.joints;
    }
    let mut near = [0.0; 6];
    let mut visited = 0.0;
    for visit in &result.visits {
        visited += travel(visit.index.joints, near);
        near = visit.index.joints;
    }
    assert!((visited - result.rotary_travel_deg).abs() < 1e-9);
    assert!(visited <= cover + 1e-9, "{visited} against {cover}");
    eprintln!("block: travel {visited:.1}° against the cover's {cover:.1}°");
}
