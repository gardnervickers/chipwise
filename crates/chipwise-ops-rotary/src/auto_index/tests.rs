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
            let Orientation::ToolAxis { axis } = suggestion.orientation else {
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
            axis: [1.0, 0.0, 0.0]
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
