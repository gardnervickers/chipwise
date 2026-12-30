//! A closed triangle solid, independent of face winding. Verify the
//! original simplicial complex, including geometric intersections, before
//! using parity. A triangle-free box by itself is *not* necessarily air.
use super::{Bounds, Budget, Class, PartMesh, Point, Prefix, Reason, Seed, Stop};
use robust::{Coord, Coord3D, orient2d, orient3d};
use std::sync::Arc;

mod topology;

type Face = [Point; 3];

struct Shell {
    surface: PartMesh,
    fingerprint: [u8; 32],
}

/// Validate a source supplied as exact triangles. An odd number of enclosing
/// shells denotes material, so a nested closed shell bounds a cavity. Open,
/// touching, overlapping, self-intersecting and incomplete surfaces are
/// unavailable. No welding by tolerance or crossing consolidation.
pub fn mesh(surface: &PartMesh) -> Option<Prefix> {
    mesh_until(surface, &mut Budget::new(16_000_000, 32 << 20, &|| false))
        .ok()
        .flatten()
}

/// Construct and validate a seed from the original source arrays, charging
/// both the retained mesh and validation scratch. No vertex displacement,
/// approximate welding or change in winding participates in the proof.
pub fn triangles_until(
    positions: &[Point],
    triangles: &[[u32; 3]],
    budget: &mut Budget<'_>,
) -> Result<Option<Prefix>, Stop> {
    budget.charge(1)?;
    let bytes = PartMesh::storage_for(triangles.len()).ok_or(Stop::Unknown(Reason::Memory))?;
    budget.reserve(bytes)?;
    let built = PartMesh::build_until(
        positions,
        triangles,
        None,
        |n| budget.charge(n),
        |_| Stop::Unknown(Reason::Unsupported),
    );
    let result = match built {
        Ok(surface) => mesh_until(&surface, budget),
        Err(Stop::Unknown(Reason::Unsupported)) => Ok(None),
        Err(stop) => Err(stop),
    };
    if !matches!(result, Ok(Some(_))) {
        budget.release(bytes);
    }
    result
}

/// Cancellable version of [mesh]. A validation refusal can be shared by
/// this immutable mesh. A resource stop or cancellation never publishes a
/// partial result and does not disable a future larger-budget attempt.
pub fn mesh_until(surface: &PartMesh, budget: &mut Budget<'_>) -> Result<Option<Prefix>, Stop> {
    budget.charge(1)?;
    let fingerprint = if let Some(key) = surface.closed_surface.get() {
        *key
    } else {
        let key = topology::validate(surface, budget)?;
        budget.charge(0)?;
        let _ = surface.closed_surface.set(key);
        key
    };
    let Some(fingerprint) = fingerprint else {
        return Ok(None);
    };
    budget.reserve(size_of::<Shell>() + 2 * size_of::<usize>())?;
    Ok(Some(Prefix::new(Arc::new(Shell {
        surface: surface.clone(),
        fingerprint,
    }))))
}

// The exact orientation predicates require no floating point overflow or
// underflow in their expansions. Every nonzero input is at least 1e-40,
// so all inputs are multiples of 2^-186, and cubic determinant terms are
// multiples of 2^-558. Products and splitting steps stay well below 2^1024.
const SMALLEST: f64 = 1e-40;
const LARGEST: f64 = 1e40;

fn plane([a, b, c]: Face, p: Point) -> f64 {
    let p3 = |[x, y, z]: Point| Coord3D { x, y, z };
    orient3d(p3(a), p3(b), p3(c), p3(p))
}

fn side(drop: usize, a: Point, b: Point, p: Point) -> f64 {
    let p2 = |v: Point| Coord {
        x: v[(drop + 1) % 3],
        y: v[(drop + 2) % 3],
    };
    orient2d(p2(a), p2(b), p2(p))
}

fn edges([a, b, c]: Face) -> [(Point, Point); 3] {
    [(a, b), (b, c), (c, a)]
}

fn envelope([a, b, c]: Face) -> Bounds {
    Bounds {
        min: std::array::from_fn(|i| a[i].min(b[i]).min(c[i])),
        max: std::array::from_fn(|i| a[i].max(b[i]).max(c[i])),
    }
}

fn same_sign(a: f64, b: f64) -> bool {
    (a > 0. && b > 0.) || (a < 0. && b < 0.)
}

/// The caller already tested the box axes. Try the triangle plane and
/// each triangle edge crossed with a box axis. Claim separation only on
/// strict inequalities. Every sign test uses the original coordinates.
fn separated(face: Face, b: Bounds) -> bool {
    let corner = |m: usize| std::array::from_fn(|i| [b.min[i], b.max[i]][(m >> i) & 1]);
    let sign = plane(face, b.min);
    if sign != 0. && (1..8).all(|i| same_sign(sign, plane(face, corner(i)))) {
        return true;
    }
    for axis in 0..3 {
        // Each directed edge bounds the triangle on the side of its
        // third vertex. The entire box must be strictly *opposite*.
        // Zero projected area puts all three vertices on the edge line.
        let third = side(axis, face[0], face[1], face[2]);
        for (a, c) in edges(face) {
            let sign = side(axis, a, c, b.min);
            if sign != 0.
                && !same_sign(sign, third)
                && (1..8).all(|i| same_sign(sign, side(axis, a, c, corner(i))))
            {
                return true;
            }
        }
    }
    false
}

/// Parity on a ray from a known surface-free point. At projected edges
/// use the symbolic perturbation (x+ε,y+ε²) as ε tends to positive zero.
/// No actual point is displaced. Vertical faces have zero projected area
/// and the perturbed ray misses them. All nonzero sides retain their sign.
fn crosses_up(face: Face, p: Point) -> bool {
    let [a, b, c] = face;
    let area = side(2, a, b, c);
    area != 0.
        && edges(face).into_iter().all(|(a, b)| {
            let mut s = side(2, a, b, p);
            if s == 0. {
                s = if a[1] != b[1] {
                    a[1] - b[1]
                } else {
                    b[0] - a[0]
                };
            }
            same_sign(area, s)
        })
        && same_sign(area, plane(face, p))
}

impl Seed for Shell {
    fn bounds(&self) -> Bounds {
        let (min, max) = self.surface.bounds();
        Bounds { min, max }
    }

    fn classify(&self, mut b: Bounds, budget: &mut Budget<'_>) -> Result<Class, Stop> {
        budget.charge(1)?;
        if !b.valid() {
            return Err(Stop::Invalid);
        }
        if !b.intersects(self.bounds()) {
            return Ok(Class::Air);
        }
        if !super::interval::representable(b) {
            return Ok(Class::Unknown(Reason::Numeric));
        }
        // Round a tiny query coordinate outwards, including the signed
        // subnormal endpoints produced by remounting a zero coordinate.
        for i in 0..3 {
            if b.min[i].abs() < SMALLEST {
                b.min[i] = if b.min[i] < 0. { -SMALLEST } else { 0. };
            }
            if b.max[i].abs() < SMALLEST {
                b.max[i] = if b.max[i] > 0. { SMALLEST } else { 0. };
            }
        }
        let mut inside = false;
        let mut high = b.max;
        high[2] = f64::INFINITY;
        let clear = self.surface.visit_box::<Stop>(b.min, high, |candidate| {
            budget.charge(1)?;
            if let Some((_, face)) = candidate {
                let extent = envelope(face);
                if b.intersects(extent) && !separated(face, b) {
                    return Ok(false);
                }
                if extent.min[0] <= b.min[0] && extent.min[1] <= b.min[1] {
                    inside ^= crosses_up(face, b.min);
                }
            }
            Ok(true)
        })?;
        Ok(if !clear {
            Class::Unknown(Reason::Boundary)
        } else if inside {
            Class::Solid
        } else {
            Class::Air
        })
    }

    fn fingerprint(&self) -> Option<[u8; 32]> {
        Some(self.fingerprint)
    }

    fn uncertainty(&self) -> Option<f64> {
        Some(0.)
    }

    fn visit_shared_allocations(&self, visit: &mut dyn FnMut(usize, usize) -> bool) {
        self.surface.visit_memory(visit);
    }
}
