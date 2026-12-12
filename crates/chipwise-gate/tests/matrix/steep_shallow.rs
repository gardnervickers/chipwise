//! Steep and shallow finishing composed by the library, as the app composes
//! it: the operation's selection split at the crossover, waterline levels
//! planned and linked on the steep band, parallel rows on the shallow band,
//! the two joined into one toolpath, then validated and lowered.
//!
//! The planar coupon is a mesa: 65 degree flanks, a 25 degree shoulder and
//! a flat top, so a 45 degree crossover gives each band its own faces. The
//! cylinder coupon's side is shallow and its end faces are upright.

use chipwise_camcheck::Fixture;
use chipwise_camcore::{
    link::{LinkOptions, OrderingMode},
    pattern::Pattern,
    pipeline::{OpInput, PlanErrorKind, Projection},
    select::Selection,
};
use chipwise_chain::{self as chain, FixtureMesh, PlanInput, Stage};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Region2, SurfaceHint, TriMesh,
    tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_surface::{
    parallel::{CuttingDirection, ParallelFinish},
    steep_shallow::{self, Bands, Slope, SlopeSplit},
    waterline::Waterline,
};
use chipwise_toolpath::{MoveKind, Span, Toolpath};

use super::{
    AxisMode, ChartKind, Failure, Observation, Probe, Strategy, XYZ, coupon::Coupon,
    surface::skin_entry,
};

const BALL: CutterShape = CutterShape::Ball { diameter: 0.8 };
const FEED: f64 = 120.0;
const CROSSOVER_DEG: f64 = 45.0;
const OVERLAP_DEG: f64 = 5.0;
/// The matrix's job tolerance.
const TOLERANCE_MM: f64 = 0.05;
/// The operation's floor, below the mesa's flanks: the lowest level, and the
/// rows' search floor.
const FLOOR: f64 = -0.6;

/// Heights of the mesa's flank top and shoulder top above its base, which
/// is the coupon's lower face.
const FLANK_RISE: f64 = 0.5;
const FLANK_DEG: f64 = 65.0;
const SHOULDER_DEG: f64 = 25.0;

/// A mesa on `min`..`max`: flanks rising from the full footprint at
/// [FLANK_DEG], a shoulder at [SHOULDER_DEG] to the top at `max.z`, and a
/// flat top. Faces: 0 the base, 1 the top, 2-5 the flanks, 6-9 the shoulder.
pub(super) fn mesa(min: Point3, max: Point3) -> TriMesh {
    let flank_top = min.z + FLANK_RISE;
    let flank_inset = FLANK_RISE / FLANK_DEG.to_radians().tan();
    let shoulder_inset = flank_inset + (max.z - flank_top) / SHOULDER_DEG.to_radians().tan();
    let ring = |inset: f64, z: f64| {
        [
            Point3::new(min.x + inset, min.y + inset, z),
            Point3::new(max.x - inset, min.y + inset, z),
            Point3::new(max.x - inset, max.y - inset, z),
            Point3::new(min.x + inset, max.y - inset, z),
        ]
    };
    let vertices = ring(0.0, min.z)
        .into_iter()
        .chain(ring(flank_inset, flank_top))
        .chain(ring(shoulder_inset, max.z))
        .collect();
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [8, 9, 10], [8, 10, 11]];
    let mut face_of = vec![FaceId(0), FaceId(0), FaceId(1), FaceId(1)];
    for i in 0..4 {
        let next = (i + 1) % 4;
        triangles.extend([
            [i, next, i + 4],
            [next, next + 4, i + 4],
            [i + 4, next + 4, i + 8],
            [next + 4, next + 8, i + 8],
        ]);
        face_of.extend([FaceId(i + 2), FaceId(i + 2), FaceId(i + 6), FaceId(i + 6)]);
    }
    let faces = (0..10)
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}

pub(super) fn run(probe: &Probe<'_>) -> Observation {
    observe(probe, &Selection::default(), |_| {})
}

/// The probe's observation, with each band's own toolpath passed to `seen`
/// when both or either planned.
fn observe(
    probe: &Probe<'_>,
    selection: &Selection,
    seen: impl FnOnce(&Bands<Toolpath>),
) -> Observation {
    let levels = Waterline {
        part: probe.bvh,
        allowance: 0.0,
        stepdown: 0.15,
        detect_flats: true,
        flat_angle_tolerance: 0.1_f64.to_radians(),
        stepover: 0.35,
        max_scallop: None,
    };
    let fixed = levels.fixed(probe.axis, FEED);
    let steep: &dyn Pattern = if probe.policy.is_constant() {
        &fixed
    } else {
        &levels
    };
    let rows = ParallelFinish {
        angle: 0.0,
        stepover: 0.35,
        direction: CuttingDirection::Zigzag,
    };
    // One region and floor for the whole operation on every chart, as the
    // host plans both bands of one finish over the same chart and depth:
    // wide enough for the cutter beside the mesa's flanks, and below them.
    let around = match probe.chart.domain() {
        Some(domain) => Region2::rectangle(domain.min, domain.max),
        None => Region2::rectangle(Point2::new(-2.6, -2.1), Point2::new(2.6, 2.1)),
    }
    .unwrap();
    let bands = match SlopeSplit::from_degrees(CROSSOVER_DEG, OVERLAP_DEG)
        .and_then(|split| split.bands(selection))
    {
        Ok(bands) => bands,
        Err(error) => {
            return Observation::Configure(chain::failure(Stage::Configure, format!("{error:?}")));
        }
    };
    probe.plan_with(
        steep,
        BALL,
        skin_entry(),
        |job| {
            job.region = Some(&around);
            job.depth = FLOOR;
            job.projection = Projection::ToolAxis;
        },
        |job, input| {
            let (planned, scene) = plan(job, input, &bands, steep, &rows)?;
            seen(&planned);
            let path = match planned {
                Bands::Both { steep, shallow } => {
                    steep_shallow::join(steep, shallow, [])
                        .map_err(|error| chain::failure(Stage::Plan, format!("{error:?}")))?
                        .0
                }
                Bands::Steep(path) | Bands::Shallow(path) => path,
            };
            Ok((Some(path), scene))
        },
    )
}

/// Plan and link each band through the chain, steep first, as the library
/// composes them, keeping the last band's clearance scene for lowering.
/// Both bands keep the job's chart, region and depth; only the pattern, its
/// projection and the band's slopes differ.
fn plan<'scene>(
    job: &OpInput<'_>,
    input: PlanInput<'_, 'scene>,
    bands: &Bands<Selection>,
    levels: &dyn Pattern,
    rows: &dyn Pattern,
) -> Result<(Bands<Toolpath>, ClearanceScene<'scene>), Failure> {
    let mut scene = None;
    let planned = steep_shallow::plan_bands(
        bands,
        |slope, selection| {
            let (pattern, links) = match slope {
                Slope::Steep => (
                    levels,
                    LinkOptions {
                        ordering: OrderingMode::ByRegion,
                        ..skin_entry()
                    },
                ),
                Slope::Shallow => (rows, skin_entry()),
            };
            let band = OpInput {
                pattern,
                ..job.clone()
            };
            let selected = band.with_selection(selection);
            // Each band is a draft: only the joined operation is finished.
            chain::draft_and_link(
                &selected.as_input(),
                PlanInput {
                    part: input.part,
                    fixtures: input.fixtures,
                    assembly: input.assembly,
                    machine: input.machine,
                    setup: input.setup,
                    tolerance: input.tolerance,
                    stock: input.stock,
                    link_options: links,
                    cancellation: input.cancellation.clone(),
                },
            )
            .map(|draft| {
                scene = Some(draft.scene);
                draft.path
            })
        },
        |failure: &Failure| failure.plan_error.as_deref(),
    )?;
    let scene = scene.expect("a planned band supplies its scene");
    Ok((planned, scene))
}

fn cuts(path: &Toolpath) -> Vec<(Point3, Point3)> {
    path.spans
        .iter()
        .flat_map(|span| match span {
            Span::ConstantAxis { moves, .. } => moves
                .iter()
                .filter(|motion| motion.kind == MoveKind::Cut)
                .map(|motion| (motion.curve.start(), motion.curve.end()))
                .collect(),
            Span::Simultaneous { samples, .. } => samples
                .windows(2)
                .filter(|pair| pair[1].kind == MoveKind::Cut)
                .map(|pair| (pair[0].tip, pair[1].tip))
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

/// Plane Fixed on three axes, through `observe`, with `fixtures` beside the
/// coupon and its bands returned beside the observation.
fn plane_fixed(
    selection: &Selection,
    fixtures: &[FixtureMesh<'_>],
) -> (Observation, Option<Bands<Toolpath>>) {
    let tolerance = ToleranceBudget::finishing()
        .scaled_to(TOLERANCE_MM)
        .unwrap();
    let coupon = Coupon::new(Strategy::SteepShallow, ChartKind::Plane, tolerance);
    let bvh = chipwise_geom::Bvh::new(&coupon.part);
    let machine = profiles::named(XYZ).unwrap();
    let setup = Setup::default();
    let fixed = chipwise_camcore::axis::Fixed(coupon.axis);
    let probe = Probe {
        strategy: Strategy::SteepShallow,
        kind: ChartKind::Plane,
        chart: coupon.chart.as_ref(),
        axis: coupon.axis,
        axis_case: AxisMode::Fixed,
        policy: &fixed,
        part: &coupon.part,
        bvh: &bvh,
        fixtures,
        stock: &coupon.stock,
        region: &coupon.region,
        rotation: coupon.rotation,
        machine: &machine,
        setup: &setup,
        tolerance,
        wrap: None,
    };
    let mut bands = None;
    let observation = observe(&probe, selection, |planned| bands = Some(planned.clone()));
    (observation, bands)
}

fn degrees(low: f64, high: f64) -> Selection {
    Selection {
        slope: Some((low.to_radians(), high.to_radians())),
        ..Selection::default()
    }
}

/// On the mesa both bands cut their own faces and the joined path lowers:
/// the levels stand beside the flanks, below the shoulder, each at one
/// height, and the rows run over the shoulder and top, above every level.
#[test]
fn both_bands_cut_their_own_faces_of_the_mesa() {
    let (observation, bands) = plane_fixed(&Selection::default(), &[]);
    assert!(
        matches!(observation, Observation::Pass(_)),
        "{}",
        observation.detail()
    );
    let Some(Bands::Both { steep, shallow }) = bands else {
        panic!("both bands should plan");
    };
    let (steep, shallow) = (cuts(&steep), cuts(&shallow));
    assert!(!steep.is_empty() && !shallow.is_empty());
    let flank_top = -0.8 + FLANK_RISE;
    let flank_inset = FLANK_RISE / FLANK_DEG.to_radians().tan();
    for (from, to) in &steep {
        assert!(
            (from.z - to.z).abs() < 1e-9,
            "a level climbs: {from:?} {to:?}"
        );
        assert!(
            from.z <= flank_top + 1e-6,
            "a level above the flanks: {from:?}"
        );
        // Beside a flank: outside the shoulder's foot.
        let outside =
            from.x.abs() > 2.0 - flank_inset - 1e-6 || from.y.abs() > 1.5 - flank_inset - 1e-6;
        assert!(outside, "a level off the flanks: {from:?}");
    }
    // The rows never reach down to the levels on the flanks. Contacts on
    // the seam between flank and shoulder can fall in either band.
    let lowest_level = steep
        .iter()
        .map(|(from, _)| from.z)
        .fold(f64::MAX, f64::min);
    for (from, to) in &shallow {
        for point in [from, to] {
            assert!(point.z > lowest_level, "a row on the flanks: {point:?}");
        }
    }
    // Rows reach the top, which no level does.
    assert!(shallow.iter().any(|(from, _)| from.z > -1e-6));
}

/// A selection that only one band meets plans only that band, and the
/// operation is that band alone. A band left out by its slopes is never
/// planned, so it cannot fail or be widened into the other's faces.
#[test]
fn a_selection_inside_one_band_plans_only_that_band() {
    let (observation, bands) = plane_fixed(&degrees(0.0, 30.0), &[]);
    assert!(
        matches!(observation, Observation::Pass(_)),
        "{}",
        observation.detail()
    );
    assert!(matches!(bands, Some(Bands::Shallow(_))), "{bands:?}");
    let (observation, bands) = plane_fixed(&degrees(60.0, 90.0), &[]);
    assert!(
        matches!(observation, Observation::Pass(_)),
        "{}",
        observation.detail()
    );
    let Some(Bands::Steep(steep)) = bands else {
        panic!("{bands:?}");
    };
    let flank_top = -0.8 + FLANK_RISE;
    assert!(
        cuts(&steep)
            .iter()
            .all(|(from, _)| from.z <= flank_top + 1e-6)
    );
}

/// A selection steeper than every face of the mesa leaves only the steep
/// band, and resolution measures each of its levels' contacts outside it:
/// the finish is refused as having nothing to cut, with that proof.
#[test]
fn a_steep_band_with_every_contact_below_its_slopes_has_nothing_to_cut() {
    let (observation, bands) = plane_fixed(&degrees(70.0, 90.0), &[]);
    assert!(bands.is_none());
    let Observation::Refuse(failure) = &observation else {
        panic!("{}", observation.detail());
    };
    let error = failure.plan_error.as_deref().expect("a planning refusal");
    assert!(steep_shallow::had_nothing_to_cut(error), "{failure}");
    if error.kind == PlanErrorKind::MotionRemoved {
        let proof = error.outside_selection.expect("proof of nothing to cut");
        assert!(proof.slope > 0 && proof.avoid == 0, "{proof:?}");
    }
}

/// Workholding hard against every flank removes every level. The shallow
/// rows still plan, but the finish is refused with the steep band's typed
/// refusal rather than published as rows alone.
#[test]
fn a_steep_band_whose_motion_is_removed_refuses_the_finish() {
    let bars = [
        (Point3::new(2.0, -2.2, -0.8), Point3::new(2.6, 2.2, -0.2)),
        (Point3::new(-2.6, -2.2, -0.8), Point3::new(-2.0, 2.2, -0.2)),
        (Point3::new(-2.0, 1.5, -0.8), Point3::new(2.0, 2.2, -0.2)),
        (Point3::new(-2.0, -2.2, -0.8), Point3::new(2.0, -1.5, -0.2)),
    ]
    .map(|(min, max)| Fixture::box_from_bounds("bar", min, max).unwrap().mesh);
    let fixtures = bars.each_ref().map(|mesh| FixtureMesh {
        name: "bar",
        mesh,
        clearance_mm: 0.05,
    });
    let (observation, bands) = plane_fixed(&Selection::default(), &fixtures);
    assert!(bands.is_none());
    let Observation::Refuse(failure) = &observation else {
        panic!("{}", observation.detail());
    };
    let error = failure.plan_error.as_deref().expect("a planning refusal");
    assert_eq!(error.kind, PlanErrorKind::MotionRemoved, "{failure}");
    // The rows alone still plan where the levels cannot.
    let (observation, _) = plane_fixed(&degrees(0.0, 30.0), &fixtures);
    assert!(
        matches!(observation, Observation::Pass(_)),
        "{}",
        observation.detail()
    );
}

/// A cancelled plan is the operation's failure, never an empty band.
#[test]
fn a_cancelled_band_is_not_an_empty_band() {
    let bands = SlopeSplit::from_degrees(CROSSOVER_DEG, OVERLAP_DEG)
        .unwrap()
        .bands(&Selection::default())
        .unwrap();
    let error = chipwise_camcore::pipeline::PlanError::new(
        &chipwise_toolpath::OpId("matrix/SteepShallow".into()),
        chipwise_camcore::pipeline::Stage::Pattern,
        None,
        PlanErrorKind::Cancelled,
        "Cancelled",
    );
    let mut calls = Vec::new();
    let result = steep_shallow::plan_bands(
        &bands,
        |slope, _| {
            calls.push(slope);
            Err::<(), _>(Failure {
                stage: Stage::Plan,
                detail: error.to_string(),
                finding: Some(Box::new(error.finding())),
                plan_error: Some(Box::new(error.clone())),
            })
        },
        |failure: &Failure| failure.plan_error.as_deref(),
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.plan_error.unwrap().kind, PlanErrorKind::Cancelled);
    assert_eq!(calls, [Slope::Steep]);
}
