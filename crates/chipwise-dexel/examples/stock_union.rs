//! Developer probe for composing cutting-history certificates. See docs/research/stock-union.
use chipwise_dexel::{
    stock::{
        PoseMove, Settings, StockShape,
        planning::{
            CuttingReplay, PlanningStock, ProfileSlab, SlabRadius, sweep_with_cutting_inset,
        },
    },
    tool::Component,
};
use chipwise_geom::array::{Point, Pose, cross, sub};
use std::{collections::BTreeMap, hint::black_box, time::Instant};

#[derive(Clone, Copy)]
struct Cell {
    lo: Point,
    hi: Point,
}

impl Cell {
    fn corners(self) -> [Point; 8] {
        std::array::from_fn(|i| std::array::from_fn(|a| [self.lo[a], self.hi[a]][i >> a & 1]))
    }
}

// Replace one coordinate by q[a] = p[a] + k[b]*p[b] + k[c]*p[c].
// Use the SAME stored coefficients in reverse. The direction is a hint,
// so its accuracy has no bearing on whether the enclosure is conservative.
#[derive(Clone, Copy)]
struct Shear {
    a: usize,
    k: Point,
}

impl Shear {
    fn from_motion(m: PoseMove) -> Option<Self> {
        let n = cross(m.from.axis, sub(m.to.tip, m.from.tip));
        let a = (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))?;
        if n[a] == 0. {
            return None;
        }
        let mut k = n.map(|c| c / n[a]);
        k[a] = 0.;
        (k != [0.; 3]).then_some(Self { a, k })
    }

    fn bound(&self, p: Point, upper: bool, inverse: bool) -> f64 {
        let out = |x: f64| if upper { x.next_up() } else { x.next_down() };
        let mut value = p[self.a];
        for (k, x) in self.k.into_iter().zip(p) {
            if k != 0. {
                let term = if inverse { -k } else { k };
                value = out(value + out(term * x));
            }
        }
        value
    }

    fn enclose(&self, mut cell: Cell) -> Cell {
        let extreme = |upper| {
            let p = std::array::from_fn(|i| {
                if (self.k[i] < 0.) != upper {
                    cell.hi[i]
                } else {
                    cell.lo[i]
                }
            });
            self.bound(p, upper, false)
        };
        let (lo, hi) = (extreme(false), extreme(true));
        cell.lo[self.a] = lo;
        cell.hi[self.a] = hi;
        cell
    }

    // At each of the four fixed (b,c) corners, round the two a endpoints
    // away from one another. Their convex hull contains the exact preimage.
    fn restore(&self, corners: &mut [Point; 8]) {
        for (i, p) in corners.iter_mut().enumerate() {
            p[self.a] = self.bound(*p, i & (1 << self.a) != 0, true);
        }
    }
}

struct Replay {
    index: CuttingReplay,
    latest: PoseMove,
}

struct Probe<'a> {
    replay: &'a CuttingReplay,
    left: usize,
    shear: Option<Shear>,
}

impl Probe<'_> {
    fn covers(&mut self, points: &[Point]) -> Option<bool> {
        self.left = self.left.checked_sub(1)?;
        Some(self.replay.covers_hull(points))
    }

    // Only a single-sweep proof or two proven children can return Some(()).
    // The child boxes share a stored boundary, even when midpoint rounds.
    fn clear(&mut self, cell: Cell, depth: u8) -> Option<()> {
        let mut corners = cell.corners();
        if let Some(shear) = self.shear {
            shear.restore(&mut corners);
        }
        if self.covers(&corners)? {
            return Some(());
        }
        if depth == 0 {
            return None;
        }
        for corner in corners {
            if !self.covers(&[corner])? {
                return None;
            }
        }

        // Prefer directions with many edges that cross between witnesses.
        // An edge failure is a heuristic, never evidence of material.
        let mut best = None;
        for axis in 0..3 {
            let mid = cell.lo[axis].midpoint(cell.hi[axis]);
            if mid <= cell.lo[axis] || mid >= cell.hi[axis] {
                continue;
            }
            let bit = 1 << axis;
            let mut missed = 0;
            for i in (0..8).filter(|i| i & bit == 0) {
                if !self.covers(&[corners[i], corners[i | bit]])? {
                    missed += 1;
                }
            }
            let score = (missed, cell.hi[axis] - cell.lo[axis], axis, mid);
            if best.is_none_or(|old| score > old) {
                best = Some(score);
            }
        }
        let (_, _, axis, mid) = best?;
        let (mut low, mut high) = (cell, cell);
        low.hi[axis] = mid;
        high.lo[axis] = mid;
        self.clear(low, depth - 1)?;
        self.clear(high, depth - 1)
    }
}

// The independent oracle uses integer half-nanometres for the projected strips.
// Every test box projects inside the travel and flute spans. The plunge control
// is a separate cylinder whose radius exceeds the box's entire radial extent.
const MM: i64 = 2_000_000;
const INSET: i64 = MM / 100;

fn covers_interval(centres: &[i64], half_width: i64, radius: i64) -> bool {
    let mut end = -half_width;
    for &centre in centres {
        if centre - radius > end {
            return false;
        }
        end = end.max(centre + radius);
    }
    end >= half_width
}

struct Case {
    group: &'static str,
    cell: Cell,
    replay: Replay,
    empty: bool,
    certifiable: bool,
}

impl Case {
    fn check(&self, (budget, oriented): (usize, bool)) -> (bool, usize) {
        if budget == 1 {
            return (self.replay.index.covers_hull(&self.cell.corners()), 1);
        }
        let mut probe = Probe {
            replay: &self.replay.index,
            left: budget,
            shear: None,
        };
        let mut cell = self.cell;
        if oriented {
            // Charge one unit for the latest-stroke lookup and frame choice.
            probe.left -= 1;
            if let Some(shear) = Shear::from_motion(self.replay.latest) {
                if probe.covers(&cell.corners()) == Some(true) {
                    return (true, budget - probe.left);
                }
                cell = shear.enclose(cell);
                probe.shear = Some(shear);
            }
        }
        let clear = probe.clear(cell, 32).is_some();
        (clear, budget - probe.left)
    }

    fn sampled_clear(&self) -> bool {
        let centre = std::array::from_fn(|a| self.cell.lo[a].midpoint(self.cell.hi[a]));
        self.cell
            .corners()
            .into_iter()
            .chain([centre])
            .all(|p| self.replay.index.covers_hull(&[p]))
    }
}

struct Snapshot(PlanningStock, PoseMove);

impl Snapshot {
    fn replay(&self) -> Replay {
        Replay {
            index: self.0.cutting_replay(),
            latest: self.1,
        }
    }
}

fn append(
    previous: Option<&Snapshot>,
    i: usize,
    axis: Point,
    height: f64,
    (from, to): (Point, Point),
) -> Snapshot {
    let shape = StockShape::Box {
        min: [-6.0; 3],
        max: [6.0; 3],
    };
    let (stock, removed) = stroke(previous, i, axis, (from, to), shape, 1.0, height);
    assert!(removed > 0.0);
    stock
}

fn stroke(
    previous: Option<&Snapshot>,
    i: usize,
    axis: Point,
    (from, to): (Point, Point),
    shape: StockShape,
    radius: f64,
    height: f64,
) -> (Snapshot, f64) {
    let tools = BTreeMap::from([(
        1,
        vec![ProfileSlab {
            z: [0.0, height],
            radius: SlabRadius::Linear {
                low: radius,
                high: radius,
            },
            component: Component::Cutter,
        }],
    )]);
    let motion = PoseMove {
        from: Pose { tip: from, axis },
        to: Pose { tip: to, axis },
        rapid: false,
        tool: Some(1),
        op: Some(i),
        line: i + 1,
        t0: i as f64,
        t1: (i + 1) as f64,
    };
    let result = sweep_with_cutting_inset(
        &[motion],
        shape,
        &tools,
        Settings::default(),
        previous.map(|s| &s.0),
        Some(INSET as f64 / MM as f64),
    )
    .unwrap();
    assert!(result.collisions.is_empty());
    (Snapshot(result.stock, motion), result.removed_mm3)
}

fn commit(axis: Point, strokes: &[(Point, Point)]) -> Replay {
    let mut stock = None;
    for (i, &stroke) in strokes.iter().enumerate() {
        stock = Some(append(stock.as_ref(), i, axis, 2.0, stroke));
    }
    stock.unwrap().replay()
}

// Held out until the search and budgets were fixed. The first pass covers
// y <= 0.2 in this box, and the perpendicular second pass covers y >= b.
fn crossed_axes() {
    let cell = Cell {
        lo: [-1., -1., 1.5],
        hi: [1., 1., 2.5],
    };
    let prefix = append(None, 0, [0., 0., 1.], 4., ([-3., -0.8, 0.], [3., -0.8, 0.]));
    let branch = |previous: Option<&Snapshot>, b| {
        append(previous, 1, [0., 1., 0.], 4., ([3., b, 2.], [-3., b, 2.]))
    };
    let check = |name, stock: &Snapshot, empty| {
        let case = Case {
            group: name,
            cell,
            replay: stock.replay(),
            empty,
            certifiable: empty,
        };
        let results = RUNS.map(|run| case.check(run));
        println!(
            "crossed {name}: sampled={} {results:?}",
            case.sampled_clear()
        );
        assert!(!results[0].0);
        assert_eq!(results[2].0, empty);
        assert_eq!(results[4].0, empty);
        assert!(empty || results.iter().all(|r| !r.0));
        case.sampled_clear()
    };
    check("before", &prefix, false);
    let overlap = branch(Some(&prefix), 0.1);
    let web = branch(Some(&prefix), 0.3);
    check("isolated overlap", &branch(None, 0.1), false);
    check("isolated web", &branch(None, 0.3), false);
    check("overlap", &overlap, true);
    assert!(check("web", &web, false));
    check("after", &prefix, false);
}

// Same projected query, asymmetric join. Both travel lengths exceed
// the 1.4 mm half-span of the query along the stroke.
fn asymmetric() {
    for overlap_nm in [71_333, -713] {
        let d = MM - overlap_nm;
        let centres = [274_622 - d, 274_622 + d];
        for (half, distractor) in [(4., false), (1.42, false), (4., true)] {
            let mut stock = None;
            for (i, s) in centres.into_iter().enumerate() {
                let offset = s as f64 / MM as f64;
                let tip = |t| [-1., 0.8 * t - 0.6 * offset, 0.6 * t + 0.8 * offset];
                stock = Some(append(
                    stock.as_ref(),
                    i,
                    [1., 0., 0.],
                    2.,
                    (tip(-half), tip(half)),
                ));
            }
            if distractor {
                stock = Some(append(
                    stock.as_ref(),
                    2,
                    [0., 0., 1.],
                    2.,
                    ([3., 4., -1.], [4., 5., -1.]),
                ));
            }
            let case = Case {
                group: "asymmetric",
                cell: Cell {
                    lo: [-0.25, -1., -1.],
                    hi: [0.25, 1., 1.],
                },
                replay: stock.unwrap().replay(),
                empty: covers_interval(&centres, MM * 7 / 5, MM),
                certifiable: covers_interval(&centres, MM * 7 / 5, MM - INSET - 1),
            };
            let results = RUNS.map(|run| case.check(run));
            println!("asymmetric {overlap_nm} nm half={half} distractor={distractor} {results:?}");
            assert!(
                results
                    .iter()
                    .all(|r| !r.0 || (case.empty && case.certifiable))
            );
        }
    }
}

fn strips(group: &'static str, centres: &[i64], width: i64, diagonal: bool) -> Case {
    let w = width as f64 / MM as f64;
    let (axis, hi, half_width) = if diagonal {
        ([1., 0., 0.], [0.25, w, w], width * 7 / 5)
    } else {
        ([0., 0., 1.], [1., w, 0.25], width)
    };
    let strokes: Vec<_> = centres
        .iter()
        .map(|&c| {
            let s = c as f64 / MM as f64;
            if diagonal {
                // Along (0,4,3), perpendicular coordinate (4z - 3y) / 5.
                ([-1., -4., -3. + 1.25 * s], [-1., 4., 3. + 1.25 * s])
            } else {
                ([-4., s, -1.], [4., s, -1.])
            }
        })
        .collect();
    Case {
        group,
        cell: Cell {
            lo: hi.map(|v| -v),
            hi,
        },
        replay: commit(axis, &strokes),
        empty: covers_interval(centres, half_width, MM),
        // No exact outer tangencies in this matrix. At the inset join itself
        // the kernel additionally erodes by a small numerical guard.
        certifiable: covers_interval(centres, half_width, MM - INSET - 1),
    }
}

fn cases() -> Vec<Case> {
    let mut cases = vec![
        strips("one", &[0], MM / 2, false),
        strips("three", &[-3_500_000, 0, 3_500_000], 5 * MM / 2, false),
        Case {
            group: "plunge",
            cell: Cell {
                lo: [-0.25; 3],
                hi: [0.25; 3],
            },
            replay: commit([0., 0., 1.], &[([0., 0., 2.], [0., 0., -1.])]),
            empty: true,
            certifiable: false,
        },
    ];
    for diagonal in [false, true] {
        for shift in [0, 250_000, 314_000] {
            for overlap_nm in [
                -100_000, -1_000, -1, 0, 1, 19_999, 20_000, 20_001, 100_000, 400_000,
            ] {
                let offset = MM - overlap_nm;
                let group = match overlap_nm {
                    ..0 => "web",
                    0..=20_000 => "margin",
                    _ if diagonal => "diagonal",
                    _ => "parallel",
                };
                let case = strips(group, &[shift - offset, shift + offset], MM, diagonal);
                if shift != 0 && overlap_nm == -1 {
                    assert!(case.sampled_clear() && !case.empty);
                }
                if case.certifiable {
                    let (clear, calls) = case.check((2048, false));
                    if !clear {
                        println!(
                            "{group} unresolved shift_mm={} overlap_nm={overlap_nm} calls={calls}",
                            shift as f64 / MM as f64
                        );
                    }
                }
                cases.push(case);
            }
        }
    }
    cases
}

const RUNS: [(usize, bool); 5] = [
    (1, false),
    (128, false),
    (2048, false),
    (128, true),
    (2048, true),
];

// Optional archived Bracket facing program. Inspect each question against
// the incoming prefix before appending its stroke. Keep both indexes in it.
fn bracket(path: std::ffi::OsString) {
    #[derive(serde::Deserialize)]
    struct Facing {
        blank_model_mm: [Point; 2],
        strokes_model_mm: [Vec<(Point, Point)>; 2],
        source_line_numbers: [Vec<usize>; 2],
    }
    let input: Facing = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let [min, max] = input.blank_model_mm;
    let shape = StockShape::Box { min, max };
    let mut stock: Option<Snapshot> = None;
    for (setup, rows) in input.strokes_model_mm.iter().enumerate() {
        let axial = 2 - setup;
        let side = 3 - axial;
        let mut axis = [0.; 3];
        axis[axial] = 1.;
        for (j, &(from, to)) in rows.iter().enumerate() {
            let line = input.source_line_numbers[setup][j];
            let last = j + 1 == rows.len();
            // The straight centre segment spans every stock X, so no end
            // cap can tighten these in-blank bounds.
            assert!(from[0].min(to[0]) < min[0] && from[0].max(to[0]) > max[0]);
            assert_eq!(from[1..], to[1..]);
            if j + 2 >= rows.len() {
                let mut row = Cell { lo: min, hi: max };
                row.lo[axial] = from[axial];
                assert!(min[axial] < from[axial] && from[axial] + 4. > max[axial]);
                row.lo[side] = min[side].max((from[side] - 12.5).next_down());
                row.hi[side] = max[side].min((from[side] + 12.5).next_up());
                let mut case = Case {
                    group: "bracket",
                    cell: row,
                    replay: stock.as_ref().unwrap().replay(),
                    empty: last,
                    certifiable: false,
                };
                for (name, offset, face) in [
                    ("row", 0., false),
                    ("inset", 0.010, false),
                    ("interior", 0.011, false),
                    ("face", 0.011, true),
                ] {
                    case.cell.lo[axial] = (from[axial] + offset).next_down().max(from[axial]);
                    case.certifiable = case.empty && offset > 0.010;
                    if face {
                        case.cell.lo[side] = min[side];
                        case.cell.hi[side] = max[side];
                    }
                    let results = RUNS.map(|run| case.check(run));
                    println!("Bracket line {line} {name} {results:?}");
                    if !case.certifiable {
                        assert!(results.iter().all(|r| !r.0));
                    }
                }
            }
            let (after, removed) =
                stroke(stock.as_ref(), line - 1, axis, (from, to), shape, 12.5, 4.);
            println!("Bracket line {line} modeled removal {removed:.9} mm³");
            stock = Some(after);
        }
    }
}

fn main() {
    let cases = cases();
    let mut times = [[0; 10]; RUNS.len()];
    for round in 0..10 {
        for j in 0..RUNS.len() {
            let i = (round + j) % RUNS.len();
            let start = Instant::now();
            for _ in 0..8 {
                for case in &cases {
                    black_box(case.check(black_box(RUNS[i])));
                }
            }
            times[i][round] = start.elapsed().as_nanos() / (cases.len() * 8) as u128;
        }
    }

    println!(
        "budget oriented group n nominal_empty inset_supported proved unknown wrong work max_work"
    );
    for ((budget, oriented), mut samples) in RUNS.into_iter().zip(times) {
        let mut rows = BTreeMap::new();
        for case in &cases {
            let (clear, calls) = case.check((budget, oriented));
            let row = rows.entry(case.group).or_insert([0usize; 8]);
            row[0] += 1;
            row[1] += case.empty as usize;
            row[2] += case.certifiable as usize;
            row[3] += clear as usize;
            row[4] += (!clear) as usize;
            row[5] += (clear && !case.empty) as usize;
            row[6] += calls;
            row[7] = row[7].max(calls);
            assert!(!clear || (case.empty && case.certifiable));
            if budget == 1 {
                assert_eq!(clear, case.group == "one");
            }
            if budget == 2048 && matches!(case.group, "parallel" | "three") {
                assert!(clear);
            }
        }
        for (group, [n, e, s, p, u, w, sum, max]) in rows {
            println!("{budget} {oriented} {group} {n} {e} {s} {p} {u} {w} {sum} {max}");
        }
        samples.sort();
        println!(
            "{budget} {oriented} median ns/query {} ({}..{})",
            samples[4].midpoint(samples[5]),
            samples[0],
            samples[9]
        );
    }
    let unsafe_samples = cases
        .iter()
        .filter(|c| !c.empty && c.sampled_clear())
        .count();
    println!("False clears from corners plus centre: {unsafe_samples}");
    crossed_axes();
    asymmetric();
    if let Some(path) = std::env::args_os().nth(1) {
        bracket(path);
    }
}
