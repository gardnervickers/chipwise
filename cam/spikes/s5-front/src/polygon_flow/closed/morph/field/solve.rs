//! S5 tracker elliptic solver from `plan/fronts_pde.rs`.

// The pocket field has zero source and boundary potentials near contact can
// be small. Use the tracker's mixed solve accuracy on the Dirichlet stencil.
const ITERATIONS: usize = 384;
const RELATIVE_RESIDUAL: f64 = 1e-10;

// Five-point Dirichlet stencil with an IC(0) preconditioner. Off-diagonal
// stencil neighbors have no triangles, so their lower factors need no fill.
pub(super) fn solve(neighbors: &[[(usize, f64); 4]], rhs: &[f64]) -> Option<Vec<f64>> {
    solve_with_tolerance(neighbors, rhs, RELATIVE_RESIDUAL, ITERATIONS)
}

pub(super) fn solve_with_tolerance(
    neighbors: &[[(usize, f64); 4]],
    rhs: &[f64],
    relative_residual: f64,
    iterations: usize,
) -> Option<Vec<f64>> {
    let n = rhs.len();
    let stencil_diagonal: Vec<_> = neighbors
        .iter()
        .map(|row| row.iter().map(|&(_, weight)| weight).sum::<f64>())
        .collect();
    let mut diagonal = vec![0.0_f64; n];
    for (i, adjacent) in neighbors.iter().enumerate() {
        let sum = adjacent[..2]
            .iter()
            .filter_map(|&(j, weight)| diagonal.get(j).map(|d| (weight / d).powi(2)))
            .sum::<f64>();
        diagonal[i] = (stencil_diagonal[i] - sum).sqrt();
    }
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let tolerance2 = dot(rhs, rhs) * relative_residual.powi(2);
    let precondition = |r: &[f64], z: &mut [f64]| {
        for (i, a) in neighbors.iter().enumerate() {
            z[i] = (r[i]
                + a[..2]
                    .iter()
                    .filter_map(|&(j, weight)| z.get(j).map(|v| weight * v / diagonal[j]))
                    .sum::<f64>())
                / diagonal[i];
        }
        for (i, a) in neighbors.iter().enumerate().rev() {
            z[i] = (z[i]
                + a[2..]
                    .iter()
                    .filter_map(|&(j, weight)| z.get(j).map(|v| weight * v))
                    .sum::<f64>()
                    / diagonal[i])
                / diagonal[i];
        }
    };
    let mut x = vec![0.0; n];
    let mut r = rhs.to_vec();
    let mut z = vec![0.0; n];
    let mut stencil = vec![0.0; n];
    if tolerance2 == 0.0 {
        return Some(x);
    }
    precondition(&r, &mut z);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    for _ in 0..iterations {
        for (i, a) in neighbors.iter().enumerate() {
            stencil[i] = stencil_diagonal[i] * p[i]
                - a.iter()
                    .filter_map(|&(j, weight)| p.get(j).map(|v| weight * v))
                    .sum::<f64>();
        }
        let alpha = rz / dot(&p, &stencil);
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * stencil[i];
        }
        if dot(&r, &r) <= tolerance2 {
            return Some(x);
        }
        precondition(&r, &mut z);
        let next = dot(&r, &z);
        let beta = next / rz;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
        rz = next;
    }
    None
}
