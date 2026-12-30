//! Produce one STEP stream for both coarse and fine imports. PartBuilder
//! returns an already meshed part and does not expose the source bytes.
use super::{L, R, W, X, Y, center, reference};
use haecceity::{
    brep::{self, Edge, Face, Loop, Solid},
    brep_write::{WriteOptions, write_step},
    geom::{Curve, Frame, Surface, V3, cross, sub, unit},
};

type Use = (usize, bool);

fn frame(origin: V3, z: V3, x: V3) -> Frame {
    Frame {
        origin,
        x,
        y: cross(z, x),
        z,
    }
}

#[derive(Default)]
struct Step {
    points: Vec<V3>,
    edges: Vec<Edge>,
    faces: Vec<Face>,
}

impl Step {
    fn vertex(&mut self, p: V3) -> usize {
        self.points.push(p);
        self.points.len() - 1
    }
    fn line(&mut self, a: usize, b: usize) -> usize {
        let origin = self.points[a];
        self.edge(
            Curve::Line {
                origin,
                dir: unit(sub(self.points[b], origin)).unwrap(),
            },
            a,
            b,
        )
    }
    fn edge(&mut self, curve: Curve, a: usize, b: usize) -> usize {
        let (start, end) = (self.points[a], self.points[b]);
        self.edges.push(Edge {
            curve,
            start,
            end,
            vertices: (a, b),
            same_sense: true,
            samples: vec![start, end],
        });
        self.edges.len() - 1
    }
    fn face(&mut self, surface: Surface, reversed: bool, wires: Vec<Vec<Use>>) {
        self.faces.push(Face {
            surface,
            reversed,
            loops: wires
                .into_iter()
                .map(|edges| Loop {
                    edges,
                    vertex: None,
                })
                .collect(),
            solid: Some(0),
            pcurves: vec![],
        });
    }
}

struct Shell {
    top: Vec<Vec<Use>>,
    bottom: Vec<Use>,
    walls: Vec<(Surface, Vec<Use>)>,
}
fn opposite(mut v: Vec<Use>) -> Vec<Use> {
    v.reverse();
    for edge in &mut v {
        edge.1 = !edge.1;
    }
    v
}

// Make both the outer boundary and the through opening using the same rules.
fn shell(p: &mut Step, x: [f64; 2], ys: &[f64], split: bool) -> Shell {
    let (f, b) = (|i| (i, true), |i| (i, false));
    let end = ys.len() - 1;
    let top_verts: Vec<_> = ys
        .iter()
        .map(|&y| x.map(|x| p.vertex(reference(x, y).0.to_array())))
        .collect();
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for (i, [a, c]) in top_verts.iter().copied().enumerate() {
        if split && i == 0 {
            let d = p.vertex(reference(7., ys[0]).0.to_array());
            rows.push(vec![p.line(a, d), p.line(d, c)]);
        } else {
            rows.push(vec![p.line(a, c)]);
        }
    }
    let mut top = vec![];
    let mut arcs = vec![];
    for i in 0..end {
        let side = if ys[i] < 0. { -1. } else { 1. };
        let span = [0, 1].map(|j| {
            let curve = Curve::Circle {
                frame: frame(center(x[j], side), [side, 0., 0.], Y),
                radius: R,
            };
            p.edge(curve, top_verts[i][j], top_verts[i + 1][j])
        });
        let mut wire: Vec<_> = rows[i].iter().copied().map(f).collect();
        wire.push(f(span[1]));
        wire.extend(rows[i + 1].iter().copied().rev().map(b));
        wire.push(b(span[0]));
        top.push(wire);
        arcs.push(span);
    }
    let floor = [0, end].map(|i| x.map(|x| p.vertex([x, ys[i], 0.])));
    let vertical = [0, 1].map(|i| [0, 1].map(|j| p.line(floor[i][j], top_verts[i * end][j])));
    let long = floor.map(|[a, c]| p.line(a, c));
    let short = [0, 1].map(|j| p.line(floor[0][j], floor[1][j]));
    let bottom = vec![f(short[0]), f(long[1]), b(short[1]), b(long[0])];
    let mut walls = vec![];
    for j in 0..2 {
        let mut wire = vec![f(long[j]), f(vertical[j][1])];
        wire.extend(rows[j * end].iter().copied().rev().map(b));
        wire.push(b(vertical[j][0]));
        let outward = if j == 0 { -1. } else { 1. };
        walls.push((
            Surface::Plane {
                frame: frame([0., ys[j * end], 0.], [0., outward, 0.], X),
            },
            if j == 0 { wire } else { opposite(wire) },
        ));
        let mut wire = vec![f(vertical[0][j])];
        wire.extend(arcs.iter().map(|span| f(span[j])));
        wire.extend([b(vertical[1][j]), b(short[j])]);
        walls.push((
            Surface::Plane {
                frame: frame([x[j], 0., 0.], [outward, 0., 0.], Y),
            },
            if j == 0 { wire } else { opposite(wire) },
        ));
    }
    Shell { top, bottom, walls }
}

pub(super) fn waves(hole: bool) -> Vec<u8> {
    let mut p = Step::default();
    let outer = shell(&mut p, [0., L], &[-W, 0., W], true);
    let opening = hole.then(|| shell(&mut p, [11.6, 12.4], &[-1.2, -0.4], false));
    let mut bottom = vec![outer.bottom];
    let mut convex = vec![outer.top[0].clone()];
    if let Some(h) = &opening {
        convex.push(opposite(h.top[0].clone()));
        bottom.push(opposite(h.bottom.clone()));
    }
    let face = |s| Surface::Cylinder {
        frame: frame(center(0., s), X, Y),
        radius: R,
    };
    p.face(face(-1.), false, convex);
    p.face(face(1.), true, vec![outer.top[1].clone()]);
    p.face(
        Surface::Plane {
            frame: frame([0.; 3], [0., 0., -1.], X),
        },
        false,
        bottom,
    );
    for (s, wire) in outer.walls {
        p.face(s, false, vec![wire]);
    }
    if let Some(h) = opening {
        for (s, wire) in h.walls {
            p.face(s, true, vec![opposite(wire)]);
        }
    }
    let solid = Solid {
        faces: (0..p.faces.len()).collect(),
    };
    let part = brep::Part::new(p.faces, p.edges, vec![solid]);
    let (bytes, report) = write_step(
        &part,
        &WriteOptions {
            name: "tangent",
            pmi: None,
        },
    )
    .unwrap();
    assert!(report.face_order_preserved);
    bytes
}
