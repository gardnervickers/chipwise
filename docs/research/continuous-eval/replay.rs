//! Independent planar stock replay for evaluate.py's whitespace protocol.
use std::collections::HashMap;
use std::io::{self, Read};

type Point = [f64; 2];
type Rings = Vec<Vec<Point>>;
type Tile = (i32, i32);

fn minus(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[derive(Clone, Copy)]
struct Chord {
    start: Point,
    end: Point,
    unit: Point,
    length: f64,
}

impl Chord {
    fn new(start: Point, end: Point) -> Self {
        let delta = minus(end, start);
        let length = delta[0].hypot(delta[1]);
        let unit = if length > 0.0 {
            [delta[0] / length, delta[1] / length]
        } else {
            [0.0, 0.0]
        };
        Self {
            start,
            end,
            unit,
            length,
        }
    }

    fn at(&self, position: f64) -> Point {
        [
            self.start[0] + position * self.unit[0],
            self.start[1] + position * self.unit[1],
        ]
    }

    fn bounds(&self, radius: f64) -> (Point, Point) {
        (
            [
                self.start[0].min(self.end[0]) - radius,
                self.start[1].min(self.end[1]) - radius,
            ],
            [
                self.start[0].max(self.end[0]) + radius,
                self.start[1].max(self.end[1]) + radius,
            ],
        )
    }

    fn distance_squared(&self, point: Point) -> f64 {
        let delta = minus(point, self.start);
        let position = dot(delta, self.unit).clamp(0.0, self.length);
        let drift = [
            delta[0] - position * self.unit[0],
            delta[1] - position * self.unit[1],
        ];
        dot(drift, drift)
    }
}

struct Region {
    rows: HashMap<i32, Vec<Chord>>,
    pitch: f64,
}

impl Region {
    fn new(rings: &Rings, pitch: f64) -> Self {
        let mut rows = HashMap::<i32, Vec<Chord>>::new();
        for ring in rings {
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                if a[1] == b[1] {
                    continue;
                }
                let low = a[1].min(b[1]);
                let high = a[1].max(b[1]);
                for row in tile_index(low, pitch)..=tile_index(high, pitch) {
                    rows.entry(row).or_default().push(Chord::new(*a, *b));
                }
            }
        }
        Self { rows, pitch }
    }

    fn contains(&self, [x, y]: Point) -> bool {
        let Some(edges) = self.rows.get(&tile_index(y, self.pitch)) else {
            return false;
        };
        let mut inside = false;
        for edge in edges {
            let [a, b] = edge.start;
            let [c, d] = edge.end;
            if (b > y) != (d > y) && x < a + (y - b) * (c - a) / (d - b) {
                inside = !inside;
            }
        }
        inside
    }
}

fn tile_index(value: f64, pitch: f64) -> i32 {
    (value / pitch).floor() as i32
}

struct Sweeps {
    radius: f64,
    tiles: HashMap<Tile, Vec<Chord>>,
}

impl Sweeps {
    fn new(radius: f64) -> Self {
        Self {
            radius,
            tiles: HashMap::new(),
        }
    }

    fn tile(&self, [x, y]: Point) -> Tile {
        (tile_index(x, self.radius), tile_index(y, self.radius))
    }

    fn insert(&mut self, chord: Chord) {
        let (low, high) = chord.bounds(self.radius);
        let (x0, y0) = self.tile(low);
        let (x1, y1) = self.tile(high);
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.tiles.entry((x, y)).or_default().push(chord);
            }
        }
    }

    fn removed(&self, point: Point) -> bool {
        self.tiles.get(&self.tile(point)).is_some_and(|chords| {
            chords
                .iter()
                .rev()
                .any(|chord| chord.distance_squared(point) <= self.radius.powi(2) + 1e-10)
        })
    }
}

/// Stratified lattice anchored in world coordinates so paired runs sample
/// identical stock, without coherent aliasing along a thin axis-aligned wall.
struct Coverage {
    origin: [i32; 2],
    size: [usize; 2],
    pitch: f64,
    stock: Vec<bool>,
    touched_by_link: Vec<bool>,
    count: usize,
}

impl Coverage {
    fn site(x: i32, y: i32, pitch: f64) -> Point {
        let mut bits = (u64::from(x as u32) << 32) | u64::from(y as u32);
        // SplitMix64 finalizer supplies two reproducible subcell offsets.
        bits ^= bits >> 30;
        bits = bits.wrapping_mul(0xbf58476d1ce4e5b9);
        bits ^= bits >> 27;
        bits = bits.wrapping_mul(0x94d049bb133111eb);
        bits ^= bits >> 31;
        let dx = (f64::from((bits >> 32) as u32) + 0.5) / 4_294_967_296.0;
        let dy = (f64::from(bits as u32) + 0.5) / 4_294_967_296.0;
        [(f64::from(x) + dx) * pitch, (f64::from(y) + dy) * pitch]
    }

    fn new(region: &Region, rings: &Rings, pitch: f64) -> Self {
        let mut low = [i32::MAX; 2];
        let mut high = [i32::MIN; 2];
        for point in rings.iter().flatten() {
            for i in 0..2 {
                let cell = tile_index(point[i], pitch);
                low[i] = low[i].min(cell);
                high[i] = high[i].max(cell);
            }
        }
        let size =
            std::array::from_fn(|i| (i64::from(high[i]) - i64::from(low[i]) + 1).max(0) as usize);
        let cells = size[0]
            .checked_mul(size[1])
            .expect("coverage lattice dimensions");
        assert!(
            cells <= 25_000_000,
            "raise --coverage-step for this stock extent"
        );
        let stock: Vec<_> = (0..cells)
            .map(|i| {
                region.contains(Self::site(
                    low[0] + (i % size[0]) as i32,
                    low[1] + (i / size[0]) as i32,
                    pitch,
                ))
            })
            .collect();
        let count = stock.iter().filter(|&&inside| inside).count();
        Self {
            origin: low,
            size,
            pitch,
            stock,
            touched_by_link: vec![false; cells],
            count,
        }
    }

    fn apply(&mut self, chord: Chord, radius: f64, removes: bool) {
        let (low, high) = chord.bounds(radius);
        let min: [i64; 2] = std::array::from_fn(|i| {
            (i64::from(tile_index(low[i], self.pitch)) - i64::from(self.origin[i])).max(0)
        });
        let max: [i64; 2] = std::array::from_fn(|i| {
            (i64::from(tile_index(high[i], self.pitch)) - i64::from(self.origin[i]))
                .min(self.size[i] as i64 - 1)
        });
        let rr = radius * radius;
        for y in min[1]..=max[1] {
            for x in min[0]..=max[0] {
                let i = y as usize * self.size[0] + x as usize;
                if self.stock[i] {
                    let p = Self::site(
                        self.origin[0] + x as i32,
                        self.origin[1] + y as i32,
                        self.pitch,
                    );
                    if chord.distance_squared(p) <= rr {
                        if removes {
                            self.stock[i] = false;
                        } else {
                            self.touched_by_link[i] = true;
                        }
                    }
                }
            }
        }
    }
}

struct Contact {
    bins: Vec<f64>,
    wrong_peak: usize,
    wrong_mm: f64,
    width_peak: f64,
    peak_position: Point,
}

impl Contact {
    fn new(angles: usize) -> Self {
        Self {
            bins: vec![0.0; angles + 1],
            wrong_peak: 0,
            wrong_mm: 0.0,
            width_peak: 0.0,
            peak_position: [0.0; 2],
        }
    }

    fn record(&mut self, step: f64, position: Point, count: usize, wrong: usize, width: f64) {
        if count > self.peak() {
            self.peak_position = position;
        }
        self.bins[count] += step;
        self.wrong_peak = self.wrong_peak.max(wrong);
        if wrong > 0 {
            self.wrong_mm += step;
        }
        self.width_peak = self.width_peak.max(width);
    }

    fn peak(&self) -> usize {
        self.bins.iter().rposition(|&mm| mm > 0.0).unwrap_or(0)
    }

    fn quantile(&self, fraction: f64) -> usize {
        let target = self.bins[1..].iter().sum::<f64>() * fraction;
        let mut cumulative = 0.0;
        for (i, mm) in self.bins.iter().enumerate().skip(1) {
            cumulative += mm;
            if cumulative >= target && cumulative > 0.0 {
                return i;
            }
        }
        0
    }
}

fn next<T: std::str::FromStr>(tokens: &mut std::str::SplitWhitespace) -> T {
    tokens
        .next()
        .expect("token")
        .parse()
        .ok()
        .expect("valid token")
}

fn points(tokens: &mut std::str::SplitWhitespace) -> Vec<Point> {
    let count = next(tokens);
    (0..count).map(|_| [next(tokens), next(tokens)]).collect()
}

fn rings(tokens: &mut std::str::SplitWhitespace) -> Rings {
    let count = next(tokens);
    (0..count).map(|_| points(tokens)).collect()
}

fn main() {
    let mut input = String::new();
    io::stdin()
        .read_to_string(&mut input)
        .expect("replay input");
    let mut tokens = input.split_whitespace();
    let radius: f64 = next(&mut tokens);
    let sample_step: f64 = next(&mut tokens);
    let coverage_step: f64 = next(&mut tokens);
    let angles: usize = next(&mut tokens);
    let domain = Region::new(&rings(&mut tokens), radius / 4.0);
    let material_rings = rings(&mut tokens);
    let material = Region::new(&material_rings, radius / 4.0);
    let mut coverage = Coverage::new(&material, &material_rings, coverage_step);
    let mut sweeps = Sweeps::new(radius);

    let da = std::f64::consts::PI / angles as f64;
    let rim: Vec<_> = (0..angles)
        .map(|i| {
            let alpha = da * (i as f64 + 0.5) - std::f64::consts::FRAC_PI_2;
            [alpha.cos(), alpha.sin()]
        })
        .collect();
    let mut lengths = [0.0; 4];
    let mut motions = [0; 4];
    let mut contacts = std::array::from_fn::<_, 4, _>(|_| Contact::new(angles));
    let mut previous_end: Option<Point> = None;
    let mut previous_chord: Option<(usize, Point, bool)> = None;
    let mut direction_breaks = [[0; 2]; 2];
    let mut hard_kinks = [[0; 2]; 2];
    let mut engaged_kinks = [[0; 2]; 2];
    let mut outside = [0.0; 4];
    let mut outside_vertices = [0; 4];
    let mut gaps = 0;
    let mut start_stock = 0;
    for _ in 0..next(&mut tokens) {
        let kind: usize = next(&mut tokens);
        let path = points(&mut tokens);
        assert!(kind <= 3);
        motions[kind] += 1;
        let Some(&first) = path.first() else { continue };
        let gap = previous_end.is_some_and(|end| Chord::new(end, first).length > 0.001);
        if gap {
            gaps += 1;
            previous_chord = None;
        }
        let new_seating = previous_end.is_none() || gap;
        previous_end = path.last().copied();
        if kind >= 2 {
            previous_chord = None;
        }
        if kind != 2 {
            outside_vertices[kind] += path.iter().filter(|&&p| !domain.contains(p)).count();
        }
        if new_seating && kind == 0 {
            // A discontinuous cut may engage stock without any documented entry.
            start_stock += usize::from(material.contains(first) && !sweeps.removed(first));
        }
        for ends in path.windows(2) {
            let chord = Chord::new(ends[0], ends[1]);
            let len = chord.length;
            if len == 0.0 {
                continue;
            }
            lengths[kind] += len;
            if kind == 2 {
                continue;
            }
            let count = (len / sample_step).ceil() as usize;
            let step = len / count as f64;
            let [u, v] = chord.unit;
            let mut first_engaged = false;
            let mut last_engaged = false;
            for i in 0..count {
                let position = chord.at((i as f64 + 0.5) * step);
                if !domain.contains(position) {
                    outside[kind] += step;
                }
                let [x, y] = position;
                let mut exposed = 0;
                let mut wrong = 0;
                let mut projection = 0.0;
                for (index, &[f, side]) in rim.iter().enumerate() {
                    let p = [
                        x + radius * (u * f - v * side),
                        y + radius * (v * f + u * side),
                    ];
                    if material.contains(p) && !sweeps.removed(p) {
                        exposed += 1;
                        wrong += usize::from(index >= angles / 2);
                        projection += f;
                    }
                }
                contacts[kind].record(step, position, exposed, wrong, radius * da * projection);
                last_engaged = kind == 0 && exposed > 0;
                if i == 0 {
                    first_engaged = last_engaged;
                }
            }
            if kind < 2 && len >= 0.001 {
                if let Some((prior_kind, prior_direction, prior_engaged)) = previous_chord {
                    let alignment = dot(prior_direction, chord.unit);
                    direction_breaks[prior_kind][kind] += usize::from(alignment < 0.5);
                    if alignment < 0.0 {
                        hard_kinks[prior_kind][kind] += 1;
                        engaged_kinks[usize::from(prior_engaged)][usize::from(first_engaged)] += 1;
                    }
                }
                previous_chord = Some((kind, chord.unit, last_engaged));
            }
            coverage.apply(chord, radius, kind != 1);
            if kind != 1 {
                sweeps.insert(chord);
            }
        }
    }
    let remaining = coverage.stock.iter().filter(|&&stock| stock).count();
    let cell_area = coverage_step * coverage_step;
    println!("initial_mm2 {:.6}", coverage.count as f64 * cell_area);
    println!("remaining_mm2 {:.6}", remaining as f64 * cell_area);
    let mut residual = String::with_capacity(coverage.stock.len().div_ceil(4) + 1);
    residual.push('0');
    for block in coverage.stock.rchunks(4) {
        let nibble = block
            .iter()
            .enumerate()
            .fold(0, |mask, (i, &stock)| mask | (u8::from(stock) << i));
        residual.push(char::from(b"0123456789abcdef"[usize::from(nibble)]));
    }
    println!("remaining_cells {residual}");
    println!(
        "removed_mm2 {:.6}",
        (coverage.count - remaining) as f64 * cell_area
    );
    println!("gaps {gaps}");
    let link_contact_cells = coverage
        .touched_by_link
        .iter()
        .filter(|&&touched| touched)
        .count();
    println!(
        "link_stock_touched_mm2 {:.6}",
        link_contact_cells as f64 * cell_area
    );
    println!("gaps_with_stock_center {start_stock}");
    for (from, from_kind) in ["cut", "link"].iter().enumerate() {
        for (to, to_kind) in ["cut", "link"].iter().enumerate() {
            println!(
                "{from_kind}_{to_kind}_turns_gt60 {}",
                direction_breaks[from][to]
            );
            println!("{from_kind}_{to_kind}_turns_gt90 {}", hard_kinks[from][to]);
        }
    }
    for (from, from_state) in ["air", "loaded"].iter().enumerate() {
        for (to, to_state) in ["air", "loaded"].iter().enumerate() {
            println!(
                "{from_state}_{to_state}_turns_gt90 {}",
                engaged_kinks[from][to]
            );
        }
    }
    for (kind, name) in ["cut", "link", "lift", "helix"].iter().enumerate() {
        let c = &contacts[kind];
        let degrees = 180.0 / angles as f64;
        println!("{name}_mm {:.6}", lengths[kind]);
        println!("{name}_motions {}", motions[kind]);
        if kind == 2 {
            continue;
        }
        println!("{name}_outside_mm {:.6}", outside[kind]);
        println!("{name}_outside_vertices {}", outside_vertices[kind]);
        println!("{name}_air_mm {:.6}", c.bins[0]);
        println!("{name}_engaged_mm {:.6}", c.bins[1..].iter().sum::<f64>());
        println!("{name}_peak_deg {:.3}", c.peak() as f64 * degrees);
        println!("{name}_p95_deg {:.3}", c.quantile(0.95) as f64 * degrees);
        println!("{name}_p99_deg {:.3}", c.quantile(0.99) as f64 * degrees);
        println!("{name}_wrong_peak_deg {:.3}", c.wrong_peak as f64 * degrees);
        println!("{name}_wrong_mm {:.6}", c.wrong_mm);
        println!("{name}_peak_width_mm {:.6}", c.width_peak);
        if c.peak() > 0 {
            println!(
                "{name}_peak_xy {:.6}/{:.6}",
                c.peak_position[0], c.peak_position[1]
            );
        } else {
            println!("{name}_peak_xy -");
        }
    }
}
