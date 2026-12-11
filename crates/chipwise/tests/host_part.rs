//! A part a host builds from its own exact geometry, with its own face ids.

use chipwise::{
    Part,
    brep::{Curve, PartBuilder, Surface, Use},
};

const X: [f64; 3] = [1., 0., 0.];
const Y: [f64; 3] = [0., 1., 0.];
const Z: [f64; 3] = [0., 0., 1.];
const DOWN: [f64; 3] = [0., 0., -1.];

/// A 40 x 30 x 10 plate with an 8 mm hole through its middle, named the
/// way a CAD host might name its faces.
fn plate_with_hole() -> Part {
    let (a, b, c, r) = (40., 30., 10., 4.);
    let mut part = PartBuilder::new();
    let corner: Vec<_> = (0..8)
        .map(|i| {
            part.vertex([
                if i & 1 == 1 { a } else { 0. },
                if i & 2 == 2 { b } else { 0. },
                if i & 4 == 4 { c } else { 0. },
            ])
        })
        .collect();
    let mut line = |from: usize, to: usize| part.edge(Curve::Line, corner[from], corner[to]);
    let [x0, x1, x2, x3, y0, y1, y2, y3, z0, z1, z2, z3] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ]
    .map(|(from, to)| line(from, to).unwrap());
    let top_rim = part.vertex([a / 2. + r, b / 2., c]);
    let bottom_rim = part.vertex([a / 2. + r, b / 2., 0.]);
    let circle = |z| Curve::Circle {
        center: [a / 2., b / 2., z],
        axis: Z,
        x: X,
        radius: r,
    };
    let top_circle = part.edge(circle(c), top_rim, top_rim).unwrap();
    let bottom_circle = part.edge(circle(0.), bottom_rim, bottom_rim).unwrap();
    let seam = part.edge(Curve::Line, bottom_rim, top_rim).unwrap();
    let (f, rv) = (Use::forward, Use::reverse);
    let plane = |origin, normal, x| Surface::Plane { origin, normal, x };
    let faces: [(&str, Surface, bool, Vec<Vec<Use>>); 7] = [
        (
            "Face<bottom>",
            plane([0., 0., 0.], DOWN, X),
            false,
            vec![vec![f(y0), f(x1), rv(y1), rv(x0)], vec![f(bottom_circle)]],
        ),
        (
            "Face<top>",
            plane([0., 0., c], Z, X),
            false,
            vec![vec![f(x2), f(y3), rv(x3), rv(y2)], vec![rv(top_circle)]],
        ),
        (
            "Face<front>",
            plane([0., 0., 0.], [0., -1., 0.], X),
            false,
            vec![vec![f(x0), f(z1), rv(x2), rv(z0)]],
        ),
        (
            "Face<back>",
            plane([0., b, 0.], Y, X),
            false,
            vec![vec![f(z2), f(x3), rv(z3), rv(x1)]],
        ),
        (
            "Face<left>",
            plane([0., 0., 0.], [-1., 0., 0.], Y),
            false,
            vec![vec![f(z0), f(y2), rv(z2), rv(y0)]],
        ),
        (
            "Face<right>",
            plane([a, 0., 0.], X, Y),
            false,
            vec![vec![f(y1), f(z3), rv(y3), rv(z1)]],
        ),
        (
            "Face<hole>",
            Surface::Cylinder {
                origin: [a / 2., b / 2., 0.],
                axis: Z,
                x: X,
                radius: r,
            },
            true,
            vec![vec![f(seam), f(top_circle), rv(seam), rv(bottom_circle)]],
        ),
    ];
    for (id, surface, reversed, loops) in faces {
        let loops: Vec<&[Use]> = loops.iter().map(Vec::as_slice).collect();
        part.face(id, surface, reversed, &loops).unwrap();
    }
    part.build("plate").unwrap()
}

#[test]
fn a_built_part_keeps_the_host_face_ids_and_its_hole_is_recognized() {
    let part = plate_with_hole();
    let bounds = part.bounds();
    assert_eq!((bounds.min, bounds.max), ([0., 0., 0.], [40., 30., 10.]));
    let hole = part.face_index("Face<hole>").unwrap();
    assert_eq!(part.host_face_id(hole), Some("Face<hole>"));
    let faces = part.inner().analysis["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 7);
    assert_eq!(faces[hole]["kind"], "cylinder", "{}", faces[hole]);
    let top = part.face_index("Face<top>").unwrap();
    assert_eq!(faces[top]["direction"], serde_json::json!([0., 0., 1.]));
    let features = part.inner().analysis["features"].as_array().unwrap();
    assert!(
        features.iter().any(|feature| feature["faces"]
            .as_array()
            .is_some_and(|faces| faces.iter().any(|face| face.as_u64() == Some(hole as u64)))),
        "{features:#?}"
    );
}

#[test]
fn the_same_geometry_names_the_same_part() {
    assert_eq!(plate_with_hole().sha256(), plate_with_hole().sha256());
}
