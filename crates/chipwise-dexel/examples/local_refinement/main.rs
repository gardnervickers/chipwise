//! Research probe for inspection from retained part-frame motions.
//! See docs/research/local-refinement/README.md for controls and limits.

use chipwise_cutter::CutterShape;
use chipwise_dexel::{
    stock::{
        NEVER_CANCELED, PlaneGrid, PoseMove, ReplayInput, Settings, StockShape, StockSource,
        SweptStock, sweep_input,
    },
    tool::Tool,
};
use chipwise_geom::array::Pose;
use std::{collections::BTreeMap, time::Instant};

const SIDE: usize = 256;
const SIZE: f64 = 0.5;
const HALF: f64 = 2.0; // blank half-width
const PITCH: f64 = 1.0 / 128.0;

struct Coupon {
    normal: [f64; 2],
    width: f64,
    offset: f64,
    nick: bool,
}

impl Coupon {
    fn new(name: &str) -> Self {
        let (normal, width, offset) = match name {
            "straight" => ([1., 0.], 0.030, 0.),
            "offset" => ([1., 0.], 0.030, 0.100),
            "diagonal" | "nick" => ([0.8, -0.6], 0.020, 0.),
            "wide" => ([0.8, -0.6], 0.050, 0.),
            _ => panic!("expected straight|offset|diagonal|nick|wide"),
        };
        Self {
            normal,
            width,
            offset,
            nick: name == "nick",
        }
    }

    // Closed form at z = -0.125 inside the inspection window. The two
    // parallel passes extend past both ends and cover both flanks.
    fn ideal(&self, x: f64, y: f64) -> bool {
        let [nx, ny] = self.normal;
        (x * nx + y * ny - self.offset).abs() < self.width * 0.5
            && (!self.nick || (y - 0.28125).abs() > 0.0625)
    }

    fn history(&self, pieces: usize) -> Vec<PoseMove> {
        let mut moves = Vec::new();
        let mut push = |tool, op, from, to| {
            let pose = |tip| Pose {
                tip,
                axis: [0., 0., 1.],
            };
            let i = moves.len();
            moves.push(PoseMove {
                from: pose(from),
                to: pose(to),
                rapid: false,
                tool: Some(tool),
                op: Some(op),
                line: i + 1,
                t0: i as f64,
                t1: (i + 1) as f64,
            });
        };

        // Eight shallow cuts away from the window. Vary segmentation
        // independently of the amount removed.
        for row in 0..8 {
            let point = |i: usize| {
                [
                    -2. + 4. * i as f64 / pieces as f64,
                    1. + row as f64 / 8.,
                    -0.0625,
                ]
            };
            for i in 0..pieces {
                push(2, 0, point(i), point(i + 1));
            }
        }
        let [nx, ny] = self.normal;
        for sign in [-1., 1.] {
            let k = self.offset + sign * (0.5 + self.width * 0.5);
            let tip = |s: f64| [nx * k - ny * s, ny * k + nx * s, -0.1875];
            push(1, 1, tip(-4.), tip(4.));
        }
        if self.nick {
            // The entire centreline misses the nominal crop. The cutter
            // overlaps it by 31.25 microns.
            push(2, 2, [-1., 0.28125, -0.1875], [1., 0.28125, -0.1875]);
        }
        moves
    }
}

fn tools() -> BTreeMap<u32, Tool> {
    [(1, 1.), (2, 0.125)]
        .map(|(number, diameter)| {
            (
                number,
                Tool::from_shape(
                    number,
                    CutterShape::Flat { diameter },
                    0.5,
                    1.,
                    diameter,
                    &[],
                )
                .unwrap(),
            )
        })
        .into()
}

#[derive(Clone, Copy)]
struct Window {
    center: [f64; 2],
    pitch: f64,
}

impl Window {
    fn plane(self) -> PlaneGrid {
        let [x, y] = self.center;
        PlaneGrid {
            origin: [x - SIZE / 2., y - SIZE / 2., -0.125],
            u: [SIZE, 0., 0.],
            v: [0., SIZE, 0.],
            dims: [SIDE; 2],
        }
    }

    fn bounds(self, mode: &str) -> StockShape {
        let mut min = [-HALF, -HALF, -0.5];
        let mut max = [HALF, HALF, 0.];
        let h = 2. * HALF / (2. * HALF / self.pitch - 1e-9).ceil();
        for axis in 0..2 {
            let lo = self.center[axis] - SIZE / 2.;
            let hi = self.center[axis] + SIZE / 2.;
            match mode {
                "coarse" | "fine" => (),
                "raw" => {
                    min[axis] = lo;
                    max[axis] = hi;
                }
                "aligned" | "selected" => {
                    // Anchor at the original blank, round outwards and
                    // retain a guard cell. Query only the requested area.
                    min[axis] = -HALF + h * (((lo + HALF) / h).floor() - 1.).max(0.);
                    max[axis] = (-HALF + h * (((hi + HALF) / h).ceil() + 1.)).min(HALF);
                }
                _ => panic!("expected coarse|fine|raw|aligned|selected"),
            }
        }
        StockShape::Box { min, max }
    }

    fn replay(self, mode: &str, moves: &[PoseMove], tools: &BTreeMap<u32, Tool>) -> SweptStock {
        // The regular routes preserve every original move. The optional
        // final-plane shortcut renumbers moves, keeping original lines.
        let bounds = self.bounds(mode);
        let selected;
        let moves = if mode == "selected" {
            let (min, max) = bounds.bounds().unwrap();
            let radii: BTreeMap<_, _> = tools
                .iter()
                .map(|(&n, t)| (n, t.revolved.profile().max_radius()))
                .collect();
            selected = moves
                .iter()
                .copied()
                .filter(|m| {
                    // Known valid, straight, vertical pose histories only.
                    // Include the entire assembly. No Z rejection.
                    assert_eq!(m.from.axis, [0., 0., 1.]);
                    assert_eq!(m.to.axis, m.from.axis);
                    let pad = radii[&m.tool.unwrap()] + self.pitch;
                    (0..2).all(|i| {
                        let a = m.from.tip[i];
                        let b = m.to.tip[i];
                        a.max(b) + pad >= min[i] && a.min(b) - pad <= max[i]
                    })
                })
                .collect::<Vec<_>>();
            selected.as_slice()
        } else {
            moves
        };
        let (stock, contacts) = sweep_input(
            ReplayInput::Poses(moves, tools),
            StockSource::Shape(bounds),
            Settings {
                spacing: (mode != "coarse").then_some(self.pitch),
                ..Default::default()
            },
            &NEVER_CANCELED,
        )
        .unwrap();
        assert!(contacts.is_empty());
        assert_eq!(stock.move_count(), moves.len());
        stock
    }

    fn reference(self, case: &Coupon) -> Vec<bool> {
        let [x, y, _] = self.plane().origin;
        let delta = |i| (i as f64 + 0.5) * SIZE / SIDE as f64;
        (0..SIDE * SIDE)
            .map(|i| case.ideal(x + delta(i % SIDE), y + delta(i / SIDE)))
            .collect()
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert!(
        (2..=6).contains(&args.len()),
        "CASE MODE [dx_mm dy_mm pitch_mm pieces_per_row]"
    );
    let param = |i: usize, default: f64| args.get(i).map_or(default, |v| v.parse().unwrap());
    let case = Coupon::new(&args[0]);
    let mode = &args[1];
    let w = Window {
        center: [param(2, 0.), param(3, 0.)],
        pitch: param(4, PITCH),
    };
    let pieces: usize = args.get(5).map_or(32, |v| v.parse().unwrap());
    // Bound both the reference geometry's domain and experiment cost.
    assert!(w.center.iter().all(|x| x.abs() <= 0.125));
    assert!((0.005..=0.1).contains(&w.pitch) && (1..=8192).contains(&pieces));
    let history = case.history(pieces);
    let tools = tools();
    let start = Instant::now();
    let stock = w.replay(mode, &history, &tools);
    let sweep_us = start.elapsed().as_micros();
    let image = stock.plane_section(w.plane(), f64::INFINITY).unwrap();
    let total_us = start.elapsed().as_micros();
    let grid = stock.grid();
    let [x, y, z] = grid.dims;
    let rows = image
        .as_chunks::<SIDE>()
        .0
        .iter()
        .filter(|row| row.contains(&true))
        .count();
    let ideal = w.reference(&case);
    let mut fp = 0;
    let mut missed = 0;
    for (&seen, &expected) in image.iter().zip(&ideal) {
        fp += usize::from(seen && !expected);
        missed += usize::from(!seen && expected);
    }
    // A compact bit mask for independent cross-process comparisons.
    let mask: String = image
        .as_chunks::<4>()
        .0
        .iter()
        .map(|group| {
            char::from_digit(group.iter().fold(0, |v, &b| v * 2 + u32::from(b)), 16).unwrap()
        })
        .collect();
    let report = serde_json::json!({
        "case": args[0], "mode": mode, "dx": w.center[0], "dy": w.center[1], "pitch": w.pitch,
        "moves": history.len(), "compiled_moves":stock.move_count(), "sweeps": stock.sweep_count(), "rays": x*y+y*z+x*z,
        "nx": x, "ny": y, "nz": z, "pitch_x": grid.pitch[0], "pitch_y": grid.pitch[1],
        "replay_us": sweep_us, "total_us": total_us, "ideal": ideal.iter().filter(|&&b| b).count(),
        "missed": missed, "extra": fp, "occupied_rows": rows, "mask": mask,
    });
    println!("{report}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_dexel::stock::{UNCUT, axes, ray_point};

    const W: Window = Window {
        center: [0., 0.],
        pitch: PITCH,
    };

    #[test]
    fn coarse_plane_loses_the_web_but_one_native_ray_still_measures_it() {
        let coupon = Coupon::new("straight");
        let history = coupon.history(1);
        let tools = tools();
        let coarse = W.replay("coarse", &history, &tools);
        let fine = W.replay("aligned", &history, &tools);
        let section = |s: &SweptStock| s.plane_section(W.plane(), f64::INFINITY).unwrap();
        assert!(!section(&coarse).contains(&true));
        assert_eq!(section(&fine), W.reference(&coupon));
        // Even on a coarse grid a transverse X ray can measure both
        // walls. Majority occupancy at an arbitrary pixel is different.
        let span = coarse
            .dexel_intervals(0, [10, 2])
            .unwrap()
            .find(|[a, b]| *a < 0. && *b > 0.)
            .unwrap();
        assert!((span[1] - span[0] - coupon.width).abs() < 1e-9);
    }

    #[test]
    fn outside_centerline_changes_the_edge_and_undo_restores_it() {
        let mut history = Coupon::new("nick").history(4);
        let tools = tools();
        let read = |moves: &[PoseMove]| {
            W.replay("aligned", moves, &tools)
                .plane_section(W.plane(), f64::INFINITY)
                .unwrap()
        };
        let before = read(&history[..history.len() - 1]);
        let after = read(&history);
        assert!(
            before
                .as_chunks::<SIDE>()
                .0
                .iter()
                .all(|row| row.contains(&true))
        );
        assert_eq!(before[..240 * SIDE], after[..240 * SIDE]);
        assert!(!after[240 * SIDE..].contains(&true));
        history.pop();
        assert_eq!(before, read(&history));
    }

    #[test]
    fn half_cell_pan_changes_unanchored_samples() {
        let w = Window {
            center: [PITCH / 2., 0.],
            ..W
        };
        let history = Coupon::new("diagonal").history(1);
        let tools = tools();
        let read = |mode| {
            w.replay(mode, &history, &tools)
                .plane_section(w.plane(), f64::INFINITY)
                .unwrap()
        };
        let whole = read("fine");
        assert_ne!(whole, read("raw"));
        assert_eq!(whole, read("aligned"));
    }

    #[test]
    fn every_clipped_ray_keeps_first_removal_and_clock() {
        let w = Window {
            center: [0.013, -0.002],
            ..W
        };
        let moves = Coupon::new("nick").history(32);
        let tools = tools();
        let local = w.replay("aligned", &moves, &tools);
        let whole = w.replay("fine", &moves, &tools);
        let g = local.grid();
        for axis in 0..3 {
            let (u, v) = axes(axis);
            for a in 0..g.dims[u] {
                for b in 0..g.dims[v] {
                    let p = ray_point(g, axis, a, b);
                    let clipped = |s: &SweptStock| {
                        let grid = s.grid();
                        let ijk = grid.coord_index(p);
                        assert_eq!(p, ray_point(grid, axis, ijk[u], ijk[v]));
                        s.runs(axis, ijk[u] + grid.dims[u] * ijk[v])
                            .filter_map(|i| {
                                let lo = i.range.low.max(g.min[axis]);
                                let hi = i.range.high.min(g.max[axis]);
                                if lo >= hi {
                                    return None;
                                }
                                let owner = (i.source != UNCUT).then(|| {
                                    let r = s.removal(i.source);
                                    (r.move_index(), r.line(), r.op())
                                });
                                Some((lo, hi, owner))
                            })
                            .collect::<Vec<_>>()
                    };
                    assert_eq!(clipped(&whole), clipped(&local));
                }
            }
        }
        for t in [256.5, 257.5, 258.5, 259.] {
            assert_eq!(
                local.plane_section(w.plane(), t).unwrap(),
                whole.plane_section(w.plane(), t).unwrap()
            );
        }
    }

    #[test]
    fn prescreening_keeps_tools_that_reach_in_from_outside() {
        let tools = tools();
        for name in ["nick", "offset", "straight"] {
            let history = Coupon::new(name).history(512);
            let direct = W.replay("aligned", &history, &tools);
            let selected = W.replay("selected", &history, &tools);
            assert!(selected.move_count() < direct.move_count());
            assert_eq!(
                direct.plane_section(W.plane(), f64::INFINITY).unwrap(),
                selected.plane_section(W.plane(), f64::INFINITY).unwrap()
            );
        }
    }

    #[test]
    fn inspect_nonbinary_sample_ties() {
        use chipwise_dexel::stock::Material;
        let moves = Coupon::new("nick").history(32);
        let tools = tools();
        for pitch in [0.012, 0.013, 0.020] {
            let w = Window {
                center: [1. / 1024.; 2],
                pitch,
            };
            let local = w.replay("aligned", &moves, &tools);
            let whole = w.replay("fine", &moves, &tools);
            let g = local.grid();
            let f = whole.grid();
            let origin = f.coord_index(g.point([0; 3]));
            let mut changed = 0;
            let mut other = 0;
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let [a, b, z] = w.plane().origin;
                    let point = [
                        a + (x as f64 + 0.5) * SIZE / SIDE as f64,
                        b + (y as f64 + 0.5) * SIZE / SIDE as f64,
                        z,
                    ];
                    let expected = whole.contains(point, f64::INFINITY);
                    changed += usize::from(local.contains(point, f64::INFINITY) != expected);
                    let idx = f.coord_index(point);
                    let fixed = std::array::from_fn(|i| idx[i] - origin[i]);
                    let seen = matches!(local.material(point, fixed), Material::Stock);
                    if fixed != g.coord_index(point) {
                        for axis in 0..3 {
                            if fixed[axis] != g.coord_index(point)[axis] {
                                let cell = (point[axis] - f.min[axis]) / f.pitch[axis];
                                assert!((cell - cell.round()).abs() < 1e-12);
                            }
                        }
                    }
                    if seen != expected {
                        other += 1;
                        // If matching indices still disagree, check for a
                        // native witness exactly on a cutter wall.
                        let on_wall = (0..3).any(|axis| {
                            let mut witness = f.point(idx);
                            witness[axis] = point[axis];
                            ((0.8 * witness[0] - 0.6 * witness[1]).abs() - 0.010).abs() < 1e-12
                        });
                        assert!(on_wall, "unexpected discrepancy at {point:?}");
                    }
                }
            }
            println!("pitch={pitch} differences={changed} using_whole_indices={other}");
        }
    }
}
