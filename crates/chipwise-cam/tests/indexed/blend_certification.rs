//! Which operations may blend their corners, and by how much: one facing
//! pass on the four-flat block, certified against the block and its blank.

use chipwise_cam::chain as product;
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_geom::tolerance::ToleranceStage;
use chipwise_kinematics::lower::LowerControl;
use chipwise_post::{PathMode, tcp};

use super::*;

const OP: &str = "a0";
const TOOL_RADIUS: f64 = 0.4;

/// A built-in profile without machine bodies.
fn bare(name: &str) -> MachineModel {
    let mut profile = profiles::named(name).unwrap().machine().clone();
    profile.additional_fields.remove("bodies");
    profile
        .additional_fields
        .remove("body_collision_exclusions");
    MachineModel::from_machine(&profile).unwrap()
}

/// The three-axis profile without machine bodies.
fn bare_xyz() -> MachineModel {
    bare("xyz")
}

/// Half the post share of the tolerance budget: the most a blend may take.
fn half_post_share() -> f64 {
    budget().share(ToleranceStage::Post) * 0.5
}

/// Certify the facing pass. `gap` puts a fixture that far beyond the cutter's
/// sweep on +X, in the clearance scene only.
fn certified(
    machine: &MachineModel,
    gap: Option<f64>,
    edit: impl FnOnce(&mut tcp::Options),
) -> tcp::Options {
    certified_with(machine, gap, edit, None)
}

/// [certified], and with a memo through the entry that builds its own scene
/// from the same part, fixture and blank.
fn certified_with(
    machine: &MachineModel,
    gap: Option<f64>,
    edit: impl FnOnce(&mut tcp::Options),
    memo: Option<&product::BlendMemo>,
) -> tcp::Options {
    certify_moves(machine, gap, edit, memo, |_| {})
}

fn certify_moves(
    machine: &MachineModel,
    gap: Option<f64>,
    edit: impl FnOnce(&mut tcp::Options),
    memo: Option<&product::BlendMemo>,
    set_moves: impl FnOnce(&mut chipwise_kinematics::Lowered),
) -> tcp::Options {
    certify_at(machine, a_axis(0.0), gap, edit, memo, set_moves)
}

/// [certify_moves], facing the flat the part-frame tool `axis` points out of.
fn certify_at(
    machine: &MachineModel,
    axis: [f64; 3],
    gap: Option<f64>,
    edit: impl FnOnce(&mut tcp::Options),
    memo: Option<&product::BlendMemo>,
    set_moves: impl FnOnce(&mut chipwise_kinematics::Lowered),
) -> tcp::Options {
    let mut case = four_flat();
    let mut setup = Setup::default();
    let stock = blank(&case);
    let index = index(machine, &setup, axis, [0.0; 6]);
    let path = Planner {
        case: &case,
        machine,
        setup: &setup,
        stock: &stock,
        index: &index,
    }
    .facing(OP, 1.3);
    push(&mut case, path, &[OP], machine, &setup);
    let paths = clone_paths(&case);
    let assemblies = case
        .tools
        .iter()
        .map(|tool| (tool.id().to_owned(), tool.assembly().unwrap()))
        .collect::<BTreeMap<_, _>>();
    let tools = assemblies
        .iter()
        .map(|(id, assembly)| {
            (
                id.clone(),
                product::LowerTool {
                    assembly,
                    axis_lever_mm: None,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    setup.gauge_lengths.extend(
        assemblies
            .iter()
            .map(|(id, assembly)| (id.clone(), assembly.reach())),
    );
    let part_scene = || {
        let mut scene = ClearanceScene::new();
        scene.add_part("coupon", &case.part, 0.0, 0.0).unwrap();
        scene
    };
    let mut lowering = product::lower(
        product::LowerInput {
            paths: &paths,
            machine,
            setup: &setup,
            tolerance: budget(),
            scene: &part_scene(),
            stock: &stock,
            remember: None,
            tools: &tools,
        },
        &LowerControl {
            cancel: None,
            progress: None,
        },
    )
    .unwrap();

    let blended = lowering
        .lowered
        .items
        .iter()
        .filter_map(|item| match item {
            LoweredItem::Move(motion) if tcp::blend_candidate(motion) => Some(motion),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(blended.len() > 1, "the facing pass has corners to blend");
    let reach = |axis: usize| {
        blended
            .iter()
            .flat_map(|motion| [motion.from[axis], motion.to[axis]])
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let fixture = gap.map(|gap| {
        let x = reach(0) + TOOL_RADIUS + gap;
        Fixture::box_from_bounds(
            "stop",
            Point3::new(x, -3.0, reach(2) - 0.5),
            Point3::new(x + 1.0, 3.0, reach(2) + 1.0),
        )
        .unwrap()
    });
    let mut scene = part_scene();
    if let Some(fixture) = &fixture {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    set_moves(&mut lowering.lowered);
    let mut options = tcp::Options {
        path_mode: Some(PathMode::Blend),
        ..tcp::Options::default()
    };
    edit(&mut options);
    let Some(memo) = memo else {
        product::certify_blending(&lowering, &paths, scene, &stock, &tools, &mut options);
        return options;
    };
    let StockShape::Box { min, max } = case.stock else {
        panic!("the four-flat block starts from a box");
    };
    let fixtures: Vec<_> = fixture
        .iter()
        .map(|fixture| product::FixtureMesh {
            name: &fixture.name,
            mesh: &fixture.mesh,
            clearance_mm: 0.0,
            retract_over: false,
        })
        .collect();
    product::certify_blending_in(
        &lowering,
        &paths,
        &product::BlendScene {
            part: &case.part,
            fixtures: &fixtures,
            allowance: 0.0,
            blank: StockBlank::Box(Aabb3 {
                min: Point3::from_array(min),
                max: Point3::from_array(max),
            }),
            blank_tolerance: 0.008,
        },
        &tools,
        &mut options,
        Some(memo),
    );
    options
}

// At Z1 the block ends at X1.8 Y1.3. Both legs clear it by 0.3 mm
// after the cutter radius. Only the rounding chord can reach the part.
fn rounded_link(
    machine: &MachineModel,
    memo: Option<&product::BlendMemo>,
    start: f64,
    feed: f64,
) -> Vec<tcp::UncheckedBlend> {
    certify_moves(
        machine,
        None,
        |opts| opts.path_mode = None,
        memo,
        |lowered| {
            let mut leg = lowered.moves().next().unwrap().clone();
            leg.motion = chipwise_kinematics::TcpMotion::Linear;
            leg.semantic = MoveKind::Link;
            leg.feed = chipwise_toolpath::Feed::PerMinute(feed);
            leg.from = [start, 2., 1., 0., 0., 0.];
            leg.to = [2.5, 2., 1., 0., 0., 0.];
            let mut next = leg.clone();
            next.from = leg.to;
            next.to[1] = -4.;
            lowered.items = vec![LoweredItem::Move(leg), LoweredItem::Move(next)];
        },
    )
    .unchecked_blends
}

#[test]
fn controller_blend_reuse_follows_the_rounding_chord_across_feed_edits() {
    let machine = bare_xyz();
    let memo = product::BlendMemo::default();
    let check = |feed| rounded_link(&machine, Some(&memo), -3.5, feed);
    // At 1000 mm/s² the 90° setback grows from 0.336 to 0.729
    // and 0.9 mm. The cutter reaches the raw corner at (2,1.58)
    // when (0.92 - setback) / sqrt(2) <= 0.4. The middle case
    // clears the part at (1.8,1.3) but enters the original stock.
    assert!(check(1100.).is_empty());
    let stock_only = check(1620.);
    assert_eq!(stock_only.len(), 1);
    assert_eq!(stock_only, rounded_link(&machine, None, -3.5, 1620.));
    let blocked = check(1800.);
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked, rounded_link(&machine, None, -3.5, 1800.));
    assert_eq!(memo.counts(), (0, 3));
    assert!(check(1100.).is_empty());
    assert_eq!(memo.counts(), (1, 3));

    // Both higher feeds reach the same half-leg limit of 3 mm.
    let fast = check(6000.);
    assert_eq!(fast.len(), 1);
    assert_eq!(check(5400.), fast);
    assert_eq!(memo.counts(), (2, 4));
}

#[test]
fn a_fast_link_rounds_into_the_part_only_without_a_limit() {
    let memo = product::BlendMemo::default();
    let check = |machine: &MachineModel, start| rounded_link(machine, Some(&memo), start, 6000.);
    let mut machine = bare_xyz();
    let warnings = check(&machine, -3.5);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].operation, OP);
    assert!(warnings[0].at.is_some());
    assert_eq!(check(&machine, -3.5).len(), 1);
    assert_eq!(memo.counts(), (1, 1));
    // Extending the incoming leg leaves this chord unchanged, but
    // the programmed path checked against it is a different one.
    assert_eq!(check(&machine, -9.).len(), 1);
    assert_eq!(memo.counts(), (1, 2));
    machine.set_controller_blend(chipwise_tools::ControllerBlend::Tolerance(0.05));
    assert!(check(&machine, -3.5).is_empty());
}

#[test]
fn a_clear_operation_blends_by_half_the_post_share_of_the_tolerance() {
    let options = certified(&bare_xyz(), None, |_| {});
    assert_eq!(options.path_mode, Some(PathMode::Blend));
    let cap = options.operation_blend_caps_mm[OP];
    assert!((cap - half_post_share()).abs() < 1e-9, "{cap}");
    assert!((cap - 0.05 * TOLERANCE).abs() < 1e-9, "{cap}");
}

#[test]
fn the_blend_tolerance_option_caps_the_blend_and_zero_turns_it_off() {
    let capped = certified(&bare_xyz(), None, |options| {
        options.blend_tolerance_mm = Some(0.001);
    });
    assert_eq!(capped.operation_blend_caps_mm[OP], 0.001);
    let off = certified(&bare_xyz(), None, |options| {
        options.blend_tolerance_mm = Some(0.0);
    });
    assert_eq!(off.operation_blend_caps_mm[OP], 0.0);
}

#[test]
fn an_exact_operation_gets_no_blend_cap() {
    let options = certified(&bare_xyz(), None, |options| {
        options.exact_operations.insert(OP.into());
    });
    assert!(!options.operation_blend_caps_mm.contains_key(OP));
}

#[test]
fn an_obstacle_inside_the_blend_margin_keeps_the_operation_exact() {
    // The sweep must clear every obstacle by the blend plus the rounding share.
    let margin = 2.0 * half_post_share();
    let near = certified(&bare_xyz(), Some(0.25 * margin), |_| {});
    assert_eq!(near.operation_blend_caps_mm[OP], 0.0);
    let far = certified(&bare_xyz(), Some(8.0 * margin), |_| {});
    assert!((far.operation_blend_caps_mm[OP] - half_post_share()).abs() < 1e-9);
}

/// An operation whose moves, tool and scene were certified before is not
/// swept again, and gets the cap it would get fresh. Another scene, or
/// another margin, is another question.
#[test]
fn a_remembered_certification_gives_the_same_caps_and_sweeps_nothing_twice() {
    let machine = bare_xyz();
    let memo = product::BlendMemo::default();
    let fresh = certified(&machine, None, |_| {});
    let first = certified_with(&machine, None, |_| {}, Some(&memo));
    assert_eq!(first.operation_blend_caps_mm, fresh.operation_blend_caps_mm);
    assert_eq!(memo.counts(), (0, 1));
    let again = certified_with(&machine, None, |_| {}, Some(&memo));
    assert_eq!(again.operation_blend_caps_mm, fresh.operation_blend_caps_mm);
    assert_eq!(memo.counts(), (1, 1), "the operation was not swept again");

    // A fixture inside the blend margin, then one well clear of it: each is
    // a scene the memo has not seen, and each gets its own answer.
    let margin = 2.0 * half_post_share();
    let near = certified_with(&machine, Some(0.25 * margin), |_| {}, Some(&memo));
    assert_eq!(near.operation_blend_caps_mm[OP], 0.0);
    assert_eq!(memo.counts(), (1, 2));
    let far = certified_with(&machine, Some(8.0 * margin), |_| {}, Some(&memo));
    assert!((far.operation_blend_caps_mm[OP] - half_post_share()).abs() < 1e-9);
    assert_eq!(memo.counts(), (1, 3));
    // The near fixture again is the scene that kept the operation exact.
    let near = certified_with(&machine, Some(0.25 * margin), |_| {}, Some(&memo));
    assert_eq!(near.operation_blend_caps_mm[OP], 0.0);
    assert_eq!(memo.counts(), (2, 3));

    // A smaller blend needs a smaller margin: asked afresh.
    let capped = certified_with(
        &machine,
        None,
        |options| options.blend_tolerance_mm = Some(0.001),
        Some(&memo),
    );
    assert_eq!(capped.operation_blend_caps_mm[OP], 0.001);
    assert_eq!(memo.counts(), (2, 4));
}

/// The side flat, faced with the tool along part +Y on a table, a head and a
/// mixed machine.
const SIDE_MACHINES: [&str; 3] = ["xyza-table", "xyzbc-head-head", "xyzbc-head-table"];

/// From #550: facing a side flat at a locked index certifies the cap that
/// facing the top flat on three axes does, on a table, a head and a mixed
/// machine. Swept along work +Z, the flat end would lie across the block
/// and the cap would be zero. An obstacle inside the margin still keeps it
/// exact.
#[test]
fn a_locked_side_index_blends_like_the_three_axis_top() {
    let top = certified(&bare_xyz(), None, |_| {}).operation_blend_caps_mm[OP];
    assert!((top - half_post_share()).abs() < 1e-9, "{top}");
    let margin = 2.0 * half_post_share();
    for profile in SIDE_MACHINES {
        let machine = bare(profile);
        let side = |gap| certify_at(&machine, a_axis(90.0), gap, |_| {}, None, |_| {});
        let clear = side(None);
        assert_eq!(clear.path_mode, Some(PathMode::Blend), "{profile}");
        assert_eq!(clear.operation_blend_caps_mm[OP], top, "{profile}");
        assert_eq!(
            side(Some(0.25 * margin)).operation_blend_caps_mm[OP],
            0.0,
            "{profile}"
        );
        assert_eq!(
            side(Some(8.0 * margin)).operation_blend_caps_mm[OP],
            top,
            "{profile}"
        );
    }
}

/// From #550: the memo names each swept pose by its tool axis as well as
/// its tip. The side facing's tips with the table turned back to A0 point
/// the flat end across the block: another question, answered afresh.
#[test]
fn a_remembered_blend_is_keyed_by_the_locked_tool_axis() {
    let machine = bare("xyza-table");
    let memo = product::BlendMemo::default();
    let side = |set_moves: fn(&mut chipwise_kinematics::Lowered)| {
        certify_at(&machine, a_axis(90.0), None, |_| {}, Some(&memo), set_moves)
            .operation_blend_caps_mm[OP]
    };
    assert!((side(|_| {}) - half_post_share()).abs() < 1e-9);
    assert_eq!(side(|_| {}), side(|_| {}));
    assert_eq!(memo.counts(), (2, 1));
    let upright = side(|lowered| {
        for item in &mut lowered.items {
            if let LoweredItem::Move(motion) = item {
                motion.from[3] = 0.0;
                motion.to[3] = 0.0;
            }
        }
    });
    assert_eq!(upright, 0.0);
    assert_eq!(memo.counts(), (2, 2));
}

/// From #550: with no path mode the controller rounds turning moves too,
/// which are not swept. A rotary machine's operations stay unchecked, as
/// before, even where every cut holds its index.
#[test]
fn controller_rounding_on_a_rotary_machine_stays_unchecked() {
    for profile in SIDE_MACHINES {
        let options = certify_at(
            &bare(profile),
            a_axis(90.0),
            None,
            |options| options.path_mode = None,
            None,
            |_| {},
        );
        assert_eq!(options.path_mode, None, "{profile}");
        assert!(options.operation_blend_caps_mm.is_empty(), "{profile}");
        assert_eq!(options.unchecked_blends.len(), 1, "{profile}");
        assert_eq!(options.unchecked_blends[0].operation, OP);
        assert_eq!(options.unchecked_blends[0].at, None);
        assert_eq!(
            options.unchecked_blends[0].reason,
            "rotary moves are not swept with corner rounding"
        );
    }
}

#[test]
fn a_machine_with_bodies_posts_exact() {
    let machine = profiles::named("xyz").unwrap();
    assert!(!machine.bodies().is_empty());
    let options = certified(&machine, None, |_| {});
    assert_eq!(options.path_mode, Some(PathMode::Exact));
    assert!(options.operation_blend_caps_mm.is_empty());
}

#[test]
fn controller_rounding_with_machine_bodies_reports_the_missing_sweep() {
    let machine = profiles::named("xyz").unwrap();
    let options = certified(&machine, None, |options| options.path_mode = None);
    assert_eq!(options.path_mode, None);
    assert!(options.operation_blend_caps_mm.is_empty());
    assert_eq!(options.unchecked_blends.len(), 1);
    let warning = &options.unchecked_blends[0];
    assert_eq!(warning.operation, OP);
    assert_eq!(warning.at, None);
    assert_eq!(
        warning.reason,
        "corner sweeps do not include the configured machine bodies"
    );
}

#[test]
fn bounded_corner_clearance_follows_the_lowered_prefix_even_on_a_memo_hit() {
    use chipwise_kinematics::TcpMotion;
    use chipwise_toolpath::Feed;
    let mut machine = bare_xyz();
    machine.set_controller_blend(chipwise_tools::ControllerBlend::Tolerance(0.31));
    let memo = product::BlendMemo::default();
    let check = |memo: Option<&product::BlendMemo>, z: f64, after: bool| {
        certify_moves(
            &machine,
            None,
            |opts| opts.path_mode = None,
            memo,
            |lowered| {
                let template = lowered.moves().next().unwrap().clone();
                let line = |kind, from, to| {
                    let mut m = template.clone();
                    m.motion = TcpMotion::Linear;
                    m.feed = Feed::PerMinute(1620.);
                    m.semantic = kind;
                    m.from = from;
                    m.to = to;
                    m.tag = None;
                    LoweredItem::Move(m)
                };
                // Three straight cuts have no corner, hence do not change
                // the original-blank memo key. The middle one crosses above
                // the part, covering 0.97 <= Y <= 1.77 at and above its floor.
                let pass = |x| [x, 1.37, z, 0., 0., 0.];
                let sweep = [(-4., -3.), (-3., 3.), (3., 4.)]
                    .map(|(a, b)| line(MoveKind::Cut, pass(a), pass(b)));
                // The diagonal from (1.771,2) to (2.5,1.271) at Z1.45.
                // Every point of its 0.4 mm sweep inside the blank has
                // Y >= 3.771 - 2 - sqrt(2)*0.4 > 1.20 and Y <= 1.58.
                let bend = |x, y| [x, y, 1.45, 0., 0., 0.];
                let corner = [
                    line(MoveKind::Link, bend(-3.5, 2.), bend(2.5, 2.)),
                    line(MoveKind::Link, bend(2.5, 2.), bend(2.5, -4.)),
                ];
                lowered.items = if after {
                    corner.into_iter().chain(sweep).collect()
                } else {
                    sweep.into_iter().chain(corner).collect()
                };
            },
        )
        .unchecked_blends
    };
    for (z, after, blocked) in [
        (1.34, false, false),
        (1.34, true, true),
        // Nominally coplanar. A controller displacement into the
        // floor is still possible, even though the XY footprint fits.
        (1.45, false, true),
        (1.50, false, true),
        (1.34, false, false),
    ] {
        let warm = check(Some(&memo), z, after);
        assert_eq!(warm, check(None, z, after));
        assert_eq!(warm.len(), usize::from(blocked), "z={z} after={after}");
    }
    assert_eq!(memo.counts(), (4, 1));
}

#[test]
fn a_bounded_fed_flat_exit_must_stay_in_the_cutting_envelope() {
    use chipwise_kinematics::TcpMotion;
    use chipwise_toolpath::Feed;
    let mut machine = bare_xyz();
    machine.set_controller_blend(chipwise_tools::ControllerBlend::Tolerance(0.05));
    let memo = product::BlendMemo::default();
    let check = |rapid: bool, lateral: f64, z: f64, kind: MoveKind| {
        certify_moves(
            &machine,
            None,
            |opts| opts.path_mode = None,
            Some(&memo),
            |lowered| {
                let mut approach = lowered.moves().next().unwrap().clone();
                approach.tag = None;
                approach.motion = TcpMotion::Linear;
                approach.from = [2.3, 3., z, 0., 0., 0.];
                approach.to = [2.3, 0., z, 0., 0., 0.];
                approach.semantic = MoveKind::Cut;
                approach.feed = Feed::PerMinute(1200.);
                let mut lift = approach.clone();
                lift.from = approach.to;
                lift.to = [2.3 + lateral, 0., 4., 0., 0., 0.];
                lift.semantic = kind;
                if rapid {
                    lift.motion = TcpMotion::Rapid;
                    lift.feed = Feed::Rapid;
                }
                lowered.items = vec![LoweredItem::Move(approach), LoweredItem::Move(lift)];
            },
        )
        .unchecked_blends
    };
    // X2.3 minus radius 0.4 reaches the allowance at X2, clear
    // of the target at X1.8. A raised cylinder still moving along
    // the original cut stays in that volume.
    assert!(check(false, 0., 1., MoveKind::Retract).is_empty());
    assert_eq!(check(true, 0., 1., MoveKind::Retract).len(), 1);
    assert_eq!(check(false, -0.05, 1., MoveKind::Retract).len(), 1);
    assert_eq!(check(false, 0., 1., MoveKind::Link).len(), 1);
    // With the flutes below the top of the blank the body can reach it.
    assert_eq!(check(false, 0., -1.2, MoveKind::Retract).len(), 1);
    assert!(check(false, 0., 1., MoveKind::Retract).is_empty());
}
