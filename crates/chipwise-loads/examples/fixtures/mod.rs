use chipwise_geom::{Curve3, Point3};
use chipwise_toolpath::{Feed, Move, MoveKind, Span, ToolpathDocument};

// All fixtures have one operation at constant Z. The dwell-free interior
// traverse isolates a stable slot, without an entry or exit transition.
pub fn coupon(points: &[[f64; 2]], feed: f64) -> ToolpathDocument {
    let mut doc = ToolpathDocument::from_json_str(include_str!("../path.json")).unwrap();
    let Span::ConstantAxis { moves, .. } = &mut doc.toolpaths[0].spans[0] else {
        unreachable!()
    };
    let at = |[x, y]: [f64; 2]| Point3::new(x, y, -2.0);
    *moves = points
        .windows(2)
        .map(|p| Move {
            curve: Curve3::Line {
                from: at(p[0]),
                to: at(p[1]),
            },
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(feed),
            tag: Default::default(),
        })
        .collect();
    doc
}

pub fn rib(crossing_feed: f64) -> ToolpathDocument {
    // Two slots 6.60 mm apart leave a 0.25 mm rib. Return across it using a
    // short block at the leading edge of contact. All connectors are in air
    // or in a cleared slot.
    let mut rib = coupon(
        &[
            [8.675, -4.],
            [8.675, 18.],
            [15.275, 18.],
            [15.275, -4.],
            [15.275, 7.],
            [15.125, 7.],
            [8.675, 7.],
        ],
        300.,
    );

    let Span::ConstantAxis { moves, .. } = &mut rib.toolpaths[0].spans[0] else {
        unreachable!()
    };
    for m in &mut moves[4..] {
        m.feed = Feed::PerMinute(crossing_feed);
    }
    rib
}
