//! A part from the host's own exact geometry: faces with the host's ids,
//! their surfaces, and the edges and loops that bound them.
//!
//! The builder makes the same boundary representation a STEP file reads
//! into, so feature recognition, picking and chamfer clearance see no
//! difference. It is written out as STEP and read back, which keeps face
//! numbering, so face index `i` is the host's face `i` and
//! [Part::host_face_id] maps picks, targets and findings back to the host.
//!
//! Surfaces are planes, cylinders, cones, spheres and tori; edges are lines
//! and circles. Lengths are in millimetres, angles in radians.

use std::f64::consts::TAU;

use haecceity::{
    brep::{self, Edge, Face, Loop, Solid},
    brep_write::{WriteOptions, write_step},
    geom::{self, Frame, V3},
};

use crate::{Error, Part};

/// Samples per full turn of a circular edge. The recognisers read edge
/// samples only as a stand-in for the exact curve.
const SAMPLES_PER_TURN: f64 = 64.0;

/// An exact surface. `axis` is the surface's normal for a plane and its
/// axis otherwise; `x` fixes the angle origin and need not be exactly
/// perpendicular to the axis.
#[derive(Clone, Copy, Debug)]
pub enum Surface {
    Plane {
        origin: V3,
        normal: V3,
        x: V3,
    },
    Cylinder {
        origin: V3,
        axis: V3,
        x: V3,
        radius: f64,
    },
    /// `radius` at `origin`, opening by `semi_angle` along `axis`.
    Cone {
        origin: V3,
        axis: V3,
        x: V3,
        radius: f64,
        semi_angle: f64,
    },
    Sphere {
        center: V3,
        axis: V3,
        x: V3,
        radius: f64,
    },
    Torus {
        center: V3,
        axis: V3,
        x: V3,
        major: f64,
        minor: f64,
    },
}

/// The curve under an edge. A line runs from the edge's start to its end;
/// a circle runs counterclockwise about `axis` from start to end, all the
/// way round when they are the same vertex.
#[derive(Clone, Copy, Debug)]
pub enum Curve {
    Line,
    Circle {
        center: V3,
        axis: V3,
        x: V3,
        radius: f64,
    },
}

/// A vertex of the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vertex(usize);

/// An edge of the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeId(usize);

/// An edge used in a face's loop: `forward` when the loop runs from the
/// edge's start to its end. Loops run counterclockwise seen from outside
/// the material: the outer loop first, then any holes.
#[derive(Clone, Copy, Debug)]
pub struct Use {
    pub edge: EdgeId,
    pub forward: bool,
}

impl Use {
    pub fn forward(edge: EdgeId) -> Self {
        Self {
            edge,
            forward: true,
        }
    }

    pub fn reverse(edge: EdgeId) -> Self {
        Self {
            edge,
            forward: false,
        }
    }
}

/// Builds one closed solid from the host's faces.
#[derive(Default)]
pub struct PartBuilder {
    vertices: Vec<V3>,
    edges: Vec<Edge>,
    faces: Vec<Face>,
    ids: Vec<String>,
}

impl PartBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn vertex(&mut self, point: V3) -> Vertex {
        self.vertices.push(point);
        Vertex(self.vertices.len() - 1)
    }

    pub fn edge(&mut self, curve: Curve, start: Vertex, end: Vertex) -> Result<EdgeId, Error> {
        let point = |vertex: Vertex| {
            self.vertices
                .get(vertex.0)
                .copied()
                .ok_or_else(|| invalid(format!("edge from an unknown vertex {}", vertex.0)))
        };
        let (from, to) = (point(start)?, point(end)?);
        let (curve, samples) = match curve {
            Curve::Line => {
                let direction = unit(sub(to, from))
                    .ok_or_else(|| invalid("a line edge needs two distinct vertices".into()))?;
                (
                    geom::Curve::Line {
                        origin: from,
                        dir: direction,
                    },
                    vec![from, to],
                )
            }
            Curve::Circle {
                center,
                axis,
                x,
                radius,
            } => {
                if !(radius > 0.0) {
                    return Err(invalid("a circle needs a positive radius".into()));
                }
                let frame = frame(center, axis, x)?;
                let curve = geom::Curve::Circle { frame, radius };
                for point in [from, to] {
                    let local = frame.to_local(point);
                    if local[2].abs() > 1e-6 || (norm(local) - radius).abs() > 1e-6 {
                        return Err(invalid(format!("{point:?} is not on its circle")));
                    }
                }
                let a = curve.parameter(from);
                let mut b = curve.parameter(to);
                while b <= a + 1e-12 {
                    b += TAU;
                }
                if start == end {
                    b = a + TAU;
                }
                let count = ((b - a) / TAU * SAMPLES_PER_TURN).ceil().max(2.0) as usize;
                let samples = (0..=count)
                    .map(|i| curve.value(a + (b - a) * i as f64 / count as f64))
                    .collect();
                (curve, samples)
            }
        };
        self.edges.push(Edge {
            curve,
            start: from,
            end: to,
            vertices: (start.0, end.0),
            same_sense: true,
            samples,
        });
        Ok(EdgeId(self.edges.len() - 1))
    }

    /// Adds a face. `reversed` says the material lies on the side the
    /// surface's normal points to (for a cylinder, a hole rather than a
    /// boss). The host's `id` comes back from [Part::host_face_id].
    pub fn face(
        &mut self,
        id: impl Into<String>,
        surface: Surface,
        reversed: bool,
        loops: &[&[Use]],
    ) -> Result<(), Error> {
        let id = id.into();
        if self.ids.contains(&id) {
            return Err(invalid(format!("face id {id} is used twice")));
        }
        if loops.is_empty() && !matches!(surface, Surface::Sphere { .. } | Surface::Torus { .. }) {
            return Err(invalid(format!("face {id} has no boundary")));
        }
        let loops = loops
            .iter()
            .map(|uses| {
                if let Some(bad) = uses.iter().find(|used| used.edge.0 >= self.edges.len()) {
                    return Err(invalid(format!(
                        "face {id} uses unknown edge {}",
                        bad.edge.0
                    )));
                }
                Ok(Loop {
                    edges: uses
                        .iter()
                        .map(|used| (used.edge.0, used.forward))
                        .collect(),
                    vertex: None,
                })
            })
            .collect::<Result<_, _>>()?;
        self.faces.push(Face {
            surface: surface.exact()?,
            reversed,
            loops,
            solid: Some(0),
            pcurves: Vec::new(),
        });
        self.ids.push(id);
        Ok(())
    }

    /// Reads the solid back as a part. `name` names the product the part is
    /// written as.
    pub fn build(self, name: &str) -> Result<Part, Error> {
        let solid = Solid {
            faces: (0..self.faces.len()).collect(),
        };
        let part = brep::Part::new(self.faces, self.edges, vec![solid]);
        let (bytes, report) = write_step(&part, &WriteOptions { name, pmi: None })
            .map_err(|error| invalid(error.to_string()))?;
        if !report.face_order_preserved {
            return Err(invalid("the faces could not keep their order".into()));
        }
        Ok(Part::from_step(&bytes)?.with_host_faces(self.ids))
    }
}

impl Surface {
    fn exact(self) -> Result<geom::Surface, Error> {
        let positive = |value: f64, what: &str| {
            if value > 0.0 {
                Ok(value)
            } else {
                Err(invalid(format!("{what} must be positive")))
            }
        };
        Ok(match self {
            Self::Plane { origin, normal, x } => geom::Surface::Plane {
                frame: frame(origin, normal, x)?,
            },
            Self::Cylinder {
                origin,
                axis,
                x,
                radius,
            } => geom::Surface::Cylinder {
                frame: frame(origin, axis, x)?,
                radius: positive(radius, "a cylinder's radius")?,
            },
            Self::Cone {
                origin,
                axis,
                x,
                radius,
                semi_angle,
            } => {
                if !(radius >= 0.0) || !(semi_angle > 0.0 && semi_angle < TAU / 4.0) {
                    return Err(invalid(
                        "a cone needs a radius of zero or more and a semi-angle under 90°".into(),
                    ));
                }
                geom::Surface::Cone {
                    frame: frame(origin, axis, x)?,
                    radius,
                    semi_angle,
                }
            }
            Self::Sphere {
                center,
                axis,
                x,
                radius,
            } => geom::Surface::Sphere {
                frame: frame(center, axis, x)?,
                radius: positive(radius, "a sphere's radius")?,
            },
            Self::Torus {
                center,
                axis,
                x,
                major,
                minor,
            } => geom::Surface::Torus {
                frame: frame(center, axis, x)?,
                major: positive(major, "a torus's major radius")?,
                minor: positive(minor, "a torus's minor radius")?,
            },
        })
    }
}

/// A right-handed orthonormal frame with `z` along `axis` and `x` toward
/// `x` with its part along the axis removed.
fn frame(origin: V3, axis: V3, x: V3) -> Result<Frame, Error> {
    let z = unit(axis).ok_or_else(|| invalid("a zero axis".into()))?;
    let along = dot(x, z);
    let x = unit(sub(x, scale(z, along)))
        .ok_or_else(|| invalid("an x direction along the axis".into()))?;
    Ok(Frame {
        origin,
        x,
        y: cross(z, x),
        z,
    })
}

fn invalid(message: String) -> Error {
    Error::InvalidPart(message)
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> Option<V3> {
    let length = norm(a);
    (length.is_finite() && length > 1e-12).then(|| scale(a, 1.0 / length))
}
