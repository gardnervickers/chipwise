use chipwise_camcore::{
    link::certify_stock_path,
    pipeline::{CancellationToken, LinkRefusal},
};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3, Vec3};
use chipwise_stockview::box_snapshot;
use chipwise_toolpath::{
    AxialRise, Feed, Move, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath, ValidateOptions,
};

#[test]
fn a_remounted_axial_rise_needs_its_cut_prefix() {
    let axis = Unit3::new(Vec3::new(3e-7, -4e-7, 1.0)).unwrap();
    let bottom = Point3::new(44.0, -25.0, 0.0);
    let top = bottom + axis.get() * 4.0;
    let bounds = Aabb3 {
        min: Point3::new(39.0, -30.0, -0.5),
        max: Point3::new(49.0, -20.0, 2.5),
    };
    let stock = box_snapshot(bounds, 0.25).unwrap();
    let cutter = Cutter::new(CutterShape::Flat { diameter: 1.2 }, 5.0).unwrap();
    let assembly = Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: 8.0,
            shank_diameter: 1.2,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();

    let rise = AxialRise::new(bottom, top, axis).unwrap();
    let mut retract = Move {
        curve: Curve3::Line {
            from: bottom,
            to: top,
        },
        kind: MoveKind::Retract,
        feed: Feed::PerMinute(180.0),
        tag: MoveTag {
            axial_rise: Some(Box::new(rise)),
            ..Default::default()
        },
    };
    assert!((rise.distance(&retract, axis).unwrap() - 4.0).abs() < 1e-12);
    assert!(rise.join_bound_mm() < 2e-12);

    let plunge = Move {
        curve: Curve3::Line {
            from: top,
            to: bottom,
        },
        kind: MoveKind::Plunge,
        feed: Feed::PerMinute(120.0),
        tag: MoveTag::default(),
    };
    let path = |moves| Toolpath {
        op: OpId("remounted-bore".into()),
        tool: ToolId("flat-1.2".into()),
        spans: vec![Span::ConstantAxis { axis, moves }],
        tolerance: Default::default(),
    };
    let options = ValidateOptions::default();
    let certify = |path: &Toolpath| {
        certify_stock_path(
            stock.as_ref(),
            &assembly,
            path,
            options.budget,
            &CancellationToken::default(),
        )
    };
    let approved = path(vec![plunge, retract.clone()]);
    approved.validate(&options).unwrap();
    certify(&approved).expect("the same cutter can withdraw along its own plunge");

    // Importing just the withdrawal preserves the command. On the pristine
    // blank, a point 1 mm up the cutter axis at the bottom pose lies inside
    // both the 5 mm flute and the blank, with positive margin on both.
    let without_cut = path(vec![retract.clone()]);
    without_cut.validate(&options).unwrap();
    let refusal = certify(&without_cut).expect_err("material still occupies the uncut bore");
    assert!(
        matches!(
            refusal.link_refusal,
            Some(LinkRefusal::StockMotion {
                leg: Some((0, 0)),
                ..
            })
        ),
        "{refusal:?}"
    );

    // A remount changes the stored station even when a fresh rise is
    // geometrically representable. The copied command belongs to old poses.
    let offset = Vec3::X * 0.125;
    retract.curve = Curve3::Line {
        from: bottom + offset,
        to: top + offset,
    };
    assert!(AxialRise::new(bottom + offset, top + offset, axis).is_some());
    assert!(rise.distance(&retract, axis).is_none());
    assert!(path(vec![retract]).validate(&options).is_err());
}
