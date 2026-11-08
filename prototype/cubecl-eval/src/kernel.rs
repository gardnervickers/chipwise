use cubecl::prelude::*;

// Five explicit buffers fit the baseline WebGPU storage binding budget. Each
// invocation owns one ray and private fixed arrays, with a variable live count.
#[cube(launch_unchecked)]
pub(crate) fn subtract_capsules(
    rays: &[f32],
    source: &[f32],
    moves: &[f32],
    output: &mut [f32],
    flags: &mut [u32],
    #[comptime] capacity: usize,
) {
    let ray = ABSOLUTE_POS;
    if ray < rays.len() / 3 {
        let axis = rays[ray * 3] as usize;
        let u = rays[ray * 3 + 1];
        let v = rays[ray * 3 + 2];
        let mut ox = f32::new(0.0);
        let mut oy = u;
        let mut oz = v;
        let mut dx = f32::new(1.0);
        let mut dy = f32::new(0.0);
        let mut dz = f32::new(0.0);
        if axis == 1 {
            ox = u;
            oy = 0.0;
            dx = 0.0;
            dy = 1.0;
        }
        if axis == 2 {
            ox = u;
            oy = v;
            oz = 0.0;
            dx = 0.0;
            dz = 1.0;
        }
        let base = ray * 33;
        let mut count = source[base] as usize;
        let mut spans = Array::<f32>::new(32usize);
        let mut next = Array::<f32>::new(32usize);
        for i in 0..count * 2 {
            spans[i] = source[base + 1 + i];
        }
        let mut overflow = false;
        let mut numerical = false;
        for m in 0..moves.len() / 7 {
            let p = m * 7;
            let ax = moves[p];
            let ay = moves[p + 1];
            let az = moves[p + 2];
            let bx = moves[p + 3];
            let by = moves[p + 4];
            let bz = moves[p + 5];
            let radius = moves[p + 6];
            // Parameterize this ray about the cut's axial origin. Keeping the
            // large world translation out of quadratic coefficients preserves
            // the same MODEL coordinates while reducing f32 cancellation.
            let shift = ax * dx + ay * dy + az * dz;
            let px = ox + shift * dx;
            let py = oy + shift * dy;
            let pz = oz + shift * dz;
            let mut low = f32::new(1.0e20);
            let mut high = f32::new(-1.0e20);
            // Endpoint balls union finite cylinder is a convex capsule.
            for end in 0..2usize {
                let mut cx = ax;
                let mut cy = ay;
                let mut cz = az;
                if end == 1 {
                    cx = bx;
                    cy = by;
                    cz = bz;
                }
                let qx = px - cx;
                let qy = py - cy;
                let qz = pz - cz;
                let center = cx * dx + cy * dy + cz * dz - shift;
                let tx = qx * (1.0 - dx);
                let ty = qy * (1.0 - dy);
                let tz = qz * (1.0 - dz);
                let gap = radius * radius - tx * tx - ty * ty - tz * tz;
                let scale = max(max(radius * radius, tx * tx + ty * ty + tz * tz), 1.0);
                if gap != 0.0 && gap.abs() <= 0.000002 * scale {
                    numerical = true;
                    break;
                }
                if gap > 0.0 {
                    let half = gap.sqrt();
                    low = min(low, center - half);
                    high = max(high, center + half);
                }
            }
            if numerical { break; }
            let abx = bx - ax;
            let aby = by - ay;
            let abz = bz - az;
            let length2 = abx * abx + aby * aby + abz * abz;
            if length2 > 0.0 {
                let length = length2.sqrt();
                let nx = abx / length;
                let ny = aby / length;
                let nz = abz / length;
                let qx = px - ax;
                let qy = py - ay;
                let qz = pz - az;
                let along0 = qx * nx + qy * ny + qz * nz;
                let step = dx * nx + dy * ny + dz * nz;
                let rx = qx - along0 * nx;
                let ry = qy - along0 * ny;
                let rz = qz - along0 * nz;
                let sx = dx - step * nx;
                let sy = dy - step * ny;
                let sz = dz - step * nz;
                let qa = sx * sx + sy * sy + sz * sz;
                let qb = rx * sx + ry * sy + rz * sz;
                let qc = rx * rx + ry * ry + rz * rz - radius * radius;
                let mut rlow = f32::new(-1.0e20);
                let mut rhigh = f32::new(1.0e20);
                let mut valid = qc < 0.0;
                if qa > 0.0 {
                    if qa < 1.0e-8 { numerical = true; break; }
                    let disc = qb * qb - qa * qc;
                    let scale = max(max((qb * qb).abs(), (qa * qc).abs()), 1.0);
                    if disc != 0.0 && disc.abs() <= 0.000002 * scale { numerical = true; break; }
                    valid = disc > 0.0;
                    if valid {
                        let root = disc.sqrt();
                        let mut signed_root = -root;
                        if qb >= 0.0 { signed_root = root; }
                        let stable = -qb - signed_root;
                        if stable == 0.0 { rlow = -qb / qa; rhigh = rlow; }
                        else {
                            rlow = min(stable / qa, qc / stable);
                            rhigh = max(stable / qa, qc / stable);
                        }
                    }
                }
                let mut alow = f32::new(-1.0e20);
                let mut ahigh = f32::new(1.0e20);
                if step == 0.0 {
                    valid = valid && along0 >= 0.0 && along0 <= length;
                } else {
                    let t0 = -along0 / step;
                    let t1 = (length - along0) / step;
                    alow = min(t0, t1);
                    ahigh = max(t0, t1);
                }
                let clow = max(rlow, alow);
                let chigh = min(rhigh, ahigh);
                if valid && clow < chigh {
                    low = min(low, clow);
                    high = max(high, chigh);
                }
            }
            low += shift;
            high += shift;
            let mut n = 0usize;
            for i in 0..count {
                let a = spans[i * 2];
                let b = spans[i * 2 + 1];
                if low >= high || high <= a || low >= b {
                    if n < capacity {
                        next[n * 2] = a;
                        next[n * 2 + 1] = b;
                    }
                    n += 1;
                } else {
                    if a < low {
                        if n < capacity {
                            next[n * 2] = a;
                            next[n * 2 + 1] = low;
                        }
                        n += 1;
                    }
                    if high < b {
                        if n < capacity {
                            next[n * 2] = high;
                            next[n * 2 + 1] = b;
                        }
                        n += 1;
                    }
                }
            }
            if n > capacity {
                overflow = true;
                break;
            }
            count = n;
            for i in 0..count * 2 {
                spans[i] = next[i];
            }
        }
        if numerical {
            flags[ray] = 2;
        } else if overflow {
            flags[ray] = 1;
        } else {
            flags[ray] = 0;
            output[base] = count as f32;
            for i in 0..count * 2 {
                output[base + 1 + i] = spans[i];
            }
        }
    }
}
