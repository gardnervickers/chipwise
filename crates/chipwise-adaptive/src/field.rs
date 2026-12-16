//! Scalar fields on the coarse grid: Euclidean distance transforms and the
//! signed distance to the tool-centre domain boundary.

pub type P = [f64; 2];

/// Values at coarse nodes. Node `(i, j)` sits at `(i + 0.5, j + 0.5)` in
/// coarse-cell coordinates.
#[derive(Clone)]
pub struct Field {
    pub width: usize,
    pub height: usize,
    pub values: Vec<f32>,
}

impl Field {
    pub fn at(&self, i: usize, j: usize) -> f32 {
        self.values[j * self.width + i]
    }

    /// Bilinear sample at coarse-cell coordinates, clamped to the grid.
    pub fn sample(&self, p: P) -> f64 {
        let x = (p[0] - 0.5).clamp(0.0, self.width as f64 - 1.001);
        let y = (p[1] - 0.5).clamp(0.0, self.height as f64 - 1.001);
        let (i, j) = (x as usize, y as usize);
        let (u, v) = (x - i as f64, y - j as f64);
        let f = |i, j| f64::from(self.at(i, j));
        (f(i, j) * (1.0 - u) + f(i + 1, j) * u) * (1.0 - v)
            + (f(i, j + 1) * (1.0 - u) + f(i + 1, j + 1) * u) * v
    }
}

/// Exact Euclidean distance, in cells, from every node to the nearest node
/// where `feature` is set (Felzenszwalb and Huttenlocher's two passes).
pub fn distance(width: usize, height: usize, feature: impl Fn(usize, usize) -> bool) -> Field {
    const FAR: f32 = 1.0e9;
    // Each column's runs down and up, swept a row at a time so the grid is
    // read in memory order.
    let mut columns = vec![FAR; width * height];
    let mut run = vec![FAR; width];
    for j in 0..height {
        for i in 0..width {
            run[i] = if feature(i, j) { 0.0 } else { run[i] + 1.0 };
            columns[j * width + i] = run[i];
        }
    }
    run.fill(FAR);
    for j in (0..height).rev() {
        for i in 0..width {
            run[i] = if feature(i, j) { 0.0 } else { run[i] + 1.0 };
            let cell = &mut columns[j * width + i];
            *cell = cell.min(run[i]);
        }
    }
    let mut values = vec![0.0f32; width * height];
    let mut hull = vec![0usize; width];
    let mut bounds = vec![0.0f32; width + 1];
    for j in 0..height {
        let row = &columns[j * width..(j + 1) * width];
        let f = |q: usize| {
            let g = row[q].min(1.0e4);
            g * g
        };
        let mut k = 0usize;
        hull[0] = 0;
        bounds[0] = f32::NEG_INFINITY;
        bounds[1] = f32::INFINITY;
        for q in 1..width {
            loop {
                let v = hull[k];
                let s = ((f(q) + (q * q) as f32) - (f(v) + (v * v) as f32))
                    / (2.0 * (q as f32 - v as f32));
                if s <= bounds[k] && k > 0 {
                    k -= 1;
                } else {
                    k += 1;
                    hull[k] = q;
                    bounds[k] = s;
                    bounds[k + 1] = f32::INFINITY;
                    break;
                }
            }
        }
        k = 0;
        for q in 0..width {
            while bounds[k + 1] < q as f32 {
                k += 1;
            }
            let v = hull[k];
            let d = q as f32 - v as f32;
            values[j * width + q] = (d * d + f(v)).sqrt();
        }
    }
    Field {
        width,
        height,
        values,
    }
}

/// The tool-centre domain: signed clearance (positive inside) with exact
/// polygon distance near the boundary.
pub struct Domain {
    /// Signed clearance at coarse nodes, in coarse cells.
    pub field: Field,
    /// Distance, in coarse cells, to the part of the domain at least
    /// `min_width / 2` clear of the boundary. A node is in the opened domain
    /// when this is at most `min_width / 2`.
    pub opened: Field,
    pub open_radius: f64,
    segments: Vec<[P; 2]>,
    buckets: Vec<Vec<u32>>,
    bucket_cells: usize,
    bucket_width: usize,
    bucket_height: usize,
    rows: Vec<Vec<u32>>,
}

const BUCKET: usize = 4;

impl Domain {
    /// `rings` are in coarse-cell coordinates, even-odd.
    pub fn new(width: usize, height: usize, rings: &[Vec<P>], open_radius: f64) -> Self {
        let mut segments = Vec::new();
        for ring in rings {
            for (k, &a) in ring.iter().enumerate() {
                let b = ring[(k + 1) % ring.len()];
                if a != b {
                    segments.push([a, b]);
                }
            }
        }
        let bucket_width = width.div_ceil(BUCKET) + 1;
        let bucket_height = height.div_ceil(BUCKET) + 1;
        let mut buckets = vec![Vec::new(); bucket_width * bucket_height];
        let mut rows = vec![Vec::new(); height + 1];
        for (index, [a, b]) in segments.iter().enumerate() {
            let x0 = (a[0].min(b[0]) / BUCKET as f64).floor().max(0.0) as usize;
            let x1 =
                ((a[0].max(b[0]) / BUCKET as f64).floor().max(0.0) as usize).min(bucket_width - 1);
            let y0 = (a[1].min(b[1]) / BUCKET as f64).floor().max(0.0) as usize;
            let y1 =
                ((a[1].max(b[1]) / BUCKET as f64).floor().max(0.0) as usize).min(bucket_height - 1);
            for by in y0..=y1 {
                for bx in x0..=x1 {
                    buckets[by * bucket_width + bx].push(index as u32);
                }
            }
            // A boundary may lie outside the grid, which is a window on it.
            let r0 = (a[1].min(b[1]).floor().max(0.0) as usize).min(height);
            let r1 = (a[1].max(b[1]).floor().max(0.0) as usize).min(height);
            for row in &mut rows[r0..=r1] {
                row.push(index as u32);
            }
        }
        let mut domain = Self {
            field: Field {
                width,
                height,
                values: Vec::new(),
            },
            opened: Field {
                width,
                height,
                values: Vec::new(),
            },
            open_radius,
            segments,
            buckets,
            bucket_cells: BUCKET,
            bucket_width,
            bucket_height,
            rows,
        };
        let inside: Vec<bool> = (0..width * height)
            .map(|n| domain.inside([(n % width) as f64 + 0.5, (n / width) as f64 + 0.5]))
            .collect();
        let to_outside = distance(width, height, |i, j| !inside[j * width + i]);
        let to_inside = distance(width, height, |i, j| inside[j * width + i]);
        let mut values = vec![0.0f32; width * height];
        for n in 0..width * height {
            let rough = if inside[n] {
                to_outside.values[n] - 0.5
            } else {
                0.5 - to_inside.values[n]
            };
            let p = [(n % width) as f64 + 0.5, (n / width) as f64 + 0.5];
            // Only cells near the boundary take the exact distance.
            let exact = if rough.abs() < 3.0 {
                domain.exact_unsigned(p)
            } else {
                None
            };
            values[n] = match exact {
                Some(exact) => {
                    if inside[n] {
                        exact as f32
                    } else {
                        -exact as f32
                    }
                }
                None => rough,
            };
        }
        domain.field.values = values;
        domain.set_opening(open_radius);
        domain
    }

    /// Reuse the signed wall field when the minimum room for the next
    /// operation changes. This has no effect on exact chord clearance.
    pub(super) fn set_opening(&mut self, radius: f64) {
        self.open_radius = radius;
        let field = &self.field;
        self.opened = distance(field.width, field.height, |i, j| {
            f64::from(field.at(i, j)) >= radius
        });
    }

    /// Even-odd containment by counting boundary crossings to the right.
    fn inside(&self, p: P) -> bool {
        let Some(row) = self.rows.get(p[1].floor().max(0.0) as usize) else {
            return false;
        };
        let mut odd = false;
        for &index in row {
            let [a, b] = self.segments[index as usize];
            if (a[1] <= p[1]) != (b[1] <= p[1])
                && a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) > p[0]
            {
                odd = !odd;
            }
        }
        odd
    }

    /// Exact distance to the boundary when it is within one bucket.
    fn exact_unsigned(&self, p: P) -> Option<f64> {
        self.distance_within(p, 1)
    }

    // The grid and boundary buckets cover a window around current stock.
    // A positive edge sample gives no clearance evidence beyond that window.
    fn window_room(&self, [x, y]: P) -> f64 {
        x.min(y)
            .min(self.field.width as f64 - x)
            .min(self.field.height as f64 - y)
    }

    /// Cover the entire chord with discs inside the polygonal domain. The
    /// grid field alone can miss a narrow island, even at the chord midpoint.
    /// A tight or unresolved chord stays a link for the arrival planner.
    pub fn contains_chord(&self, a: P, b: P, margin: f64, resolution: f64) -> bool {
        // The window inset by the margin is convex.
        if self.window_room(a).min(self.window_room(b)) < margin || !self.inside(a) {
            return false;
        }
        let length = super::dist(a, b);
        // A transit may request a margin greater than the boundary index's
        // bucket size, especially on finer grids. Search far enough to make
        // forward progress even when there are no nearby boundary segments.
        let bucket = self.bucket_cells as f64;
        let reach = (margin / bucket + 0.5).ceil().max(1.) as i64;
        let mut along = 0.;
        let mut p = a;
        loop {
            // No boundary within the search proves at least that much room.
            // Stay strictly inside each disc, so the next centre is inside too.
            let room = self
                .distance_within(p, reach)
                .unwrap_or(bucket * reach as f64);
            let advance = room - margin;
            if advance >= length - along {
                return true;
            }
            if advance < resolution {
                return false;
            }
            along += advance;
            let t = along / length;
            p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
        }
    }

    /// Exact radius of a disc centred at p, bounded by the caller's search.
    pub fn inscribed_radius(&self, p: P, limit: f64) -> Option<f64> {
        if !self.inside(p) {
            return None;
        }
        let reach = (limit / self.bucket_cells as f64).ceil() as i64;
        let reach = reach.min(self.bucket_width.max(self.bucket_height) as i64);
        self.distance_within(p, reach)
            .filter(|&d| d <= limit && d <= self.window_room(p))
    }

    fn distance_within(&self, p: P, reach: i64) -> Option<f64> {
        let bx = (p[0] / self.bucket_cells as f64).floor() as i64;
        let by = (p[1] / self.bucket_cells as f64).floor() as i64;
        let mut best = f64::INFINITY;
        for y in by - reach..=by + reach {
            for x in bx - reach..=bx + reach {
                if x < 0 || y < 0 || x >= self.bucket_width as i64 || y >= self.bucket_height as i64
                {
                    continue;
                }
                for &index in &self.buckets[y as usize * self.bucket_width + x as usize] {
                    let [a, b] = self.segments[index as usize];
                    let e = [b[0] - a[0], b[1] - a[1]];
                    let t = (((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1])
                        / (e[0] * e[0] + e[1] * e[1]))
                        .clamp(0.0, 1.0);
                    let d = chipwise_trig::hypot(p[0] - a[0] - t * e[0], p[1] - a[1] - t * e[1]);
                    best = best.min(d);
                }
            }
        }
        (best <= reach as f64 * self.bucket_cells as f64).then_some(best)
    }

    /// Signed clearance to the domain clipped to the planning window.
    pub fn clearance(&self, p: P) -> f64 {
        let window = self.window_room(p);
        if window <= 0.0 {
            return window;
        }
        let rough = self.field.sample(p);
        if rough.abs() >= 2.0 {
            return rough.min(window);
        }
        match self.exact_unsigned(p) {
            Some(exact) => {
                if self.inside(p) {
                    exact.min(window)
                } else {
                    -exact
                }
            }
            None => rough.min(window),
        }
    }

    /// Whether node `(i, j)` lies in the domain opened by `open_radius`, or
    /// within half that radius of it: the opening rounds off every corner
    /// of the domain, and the stock there would be left for no reason.
    pub fn open_at(&self, i: usize, j: usize) -> bool {
        f64::from(self.opened.at(i, j)) <= self.open_radius * 1.5 + 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_clearance_crosses_free_buckets_but_not_a_thin_island() {
        // A fixed travel clearance spans more buckets on a fine grid.
        // There is no boundary at the start, even in adjacent buckets.
        let boundary = vec![[0., 0.], [100., 0.], [100., 60.], [0., 60.]];
        let sliver = vec![[56.2, 22.], [56.3, 22.], [56.3, 45.], [56.2, 45.]];
        let domain = Domain::new(100, 60, &[boundary, sliver], 0.);
        let margin = BUCKET as f64 * 1.5;
        let crosses = |y| domain.contains_chord([20., y], [80., y], margin, 0.001);
        assert!(crosses(15.));
        assert!(!crosses(16.1)); // Centre line in air but less than the requested margin.
        assert!(!crosses(33.));
    }

    #[test]
    fn a_cropped_interior_cannot_certify_motion_beyond_the_grid() {
        // Every raster node is inside. Even an unbounded distance transform
        // cannot establish clearance outside the indexed rectangle.
        let ring = vec![[-40., -40.], [60., -40.], [60., 60.], [-40., 60.]];
        let d = Domain::new(12, 8, &[ring], 1.);
        for p in [[-1., 4.], [13., 4.], [6., -1.], [6., 9.]] {
            assert!(d.clearance(p) < 0.);
            assert!(!d.contains_chord([6., 4.], p, 0.1, 0.01));
        }
        assert_eq!(d.clearance([6., 0.25]), 0.25);
        assert!(!d.contains_chord([6., 4.], [6., 0.25], 0.5, 0.01));
        assert!(d.contains_chord([6., 4.], [6., 0.5], 0.5, 0.01));
        assert!(d.inscribed_radius([6., 4.], 50.).is_none());
    }
}
