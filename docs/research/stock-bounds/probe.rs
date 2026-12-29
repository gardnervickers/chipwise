use camlib::{
    dexel::{Axis, DexelGrid, DexelModel, DexelStock, DexelStockSpec},
    motion::{Curve, Motion, MoveKind, Vec3},
    stock::{Stock, StockSpec, SweepOptions},
    tool::{Cutter, CutterShape, HolderSection, PreparedAssembly, ToolAssembly},
};
use serde_json::{Value, json};
use std::{array, fs, time::Instant};

type Prism = [Vec3; 2];
type Stroke = [Vec3; 2];

const EPS: f64 = 1e-8;
const CANCEL: fn() -> bool = || false;

fn stock_field([min_mm, max_mm]: Prism, cell_size_mm: f64) -> Stock {
    Stock::new(StockSpec {
        version: 1,
        units: "mm".into(),
        min_mm,
        max_mm,
        cell_size_mm,
        max_cells: 3_000_000,
    })
    .unwrap()
}

fn stock_dexel([min_mm, max_mm]: Prism, cell_size_mm: f64) -> DexelStock {
    DexelStock::new(DexelStockSpec {
        version: 1,
        units: "mm".into(),
        model: DexelModel::TriDexel,
        min_mm,
        max_mm,
        cell_size_mm,
        max_rays: 3_000_000,
        max_intervals: 12_000_000,
        blank: None,
    })
    .unwrap()
}

fn mill(diameter_mm: f64, cutting_length_mm: f64, real_holder: bool) -> PreparedAssembly {
    ToolAssembly {
        id: "flat".into(),
        cutter: Cutter {
            id: "flat-cutter".into(),
            name: "Flat swept envelope".into(),
            shape: CutterShape::Flat,
            diameter_mm,
            cutting_length_mm,
            overall_length_mm: 55.,
            shank_diameter_mm: if real_holder { 16. } else { diameter_mm },
            flutes: 3,
            center_cutting: true,
            material: String::new(),
            neck: None,
        },
        stickout_mm: 25.,
        gauge_length_mm: 60.,
        holders: vec![HolderSection {
            z_min_mm: 25.,
            z_max_mm: 60.,
            radius_min_mm: 16.,
            radius_max_mm: 16.,
        }],
    }
    .prepare()
    .unwrap()
}

fn motion(id: u64, operation: &str, [start, end]: Stroke) -> Motion {
    Motion {
        id,
        operation: operation.into(),
        tool: "flat".into(),
        kind: MoveKind::Cut,
        curve: Curve::Line { start, end },
        feed_mm_min: Some(600.),
        axis: Default::default(),
    }
}

fn volume([lo, hi]: Prism) -> f64 {
    (0..3).map(|i| (hi[i] - lo[i]).max(0.)).product()
}

fn common([alo, ahi]: Prism, [blo, bhi]: Prism) -> f64 {
    volume([
        array::from_fn(|i| alo[i].max(blo[i])),
        array::from_fn(|i| ahi[i].min(bhi[i])),
    ])
}

fn prism_for_span(mut cell: Prism, axis: usize, span: [f64; 2]) -> Prism {
    [cell[0][axis], cell[1][axis]] = span;
    cell
}

fn material_volume(truth: &[Prism], prism: Prism) -> f64 {
    truth.iter().map(|&solid| common(solid, prism)).sum()
}

fn errors(
    truth: &[Prism],
    cell: Prism,
    axis: usize,
    certain: &[[f64; 2]],
    possible: &[[f64; 2]],
) -> [f64; 2] {
    let false_solid: f64 = certain
        .iter()
        .map(|&span| {
            let p = prism_for_span(cell, axis, span);
            volume(p) - material_volume(truth, p)
        })
        .sum();
    let retained: f64 = possible
        .iter()
        .map(|&span| material_volume(truth, prism_for_span(cell, axis, span)))
        .sum();
    [
        false_solid.max(0.),
        (material_volume(truth, cell) - retained).max(0.),
    ]
}

fn add_error(total: &mut [f64; 2], error: [f64; 2]) {
    for i in 0..2 {
        total[i] += error[i];
    }
}

fn grid_cell(stock: &DexelStock, axis: usize, index: usize) -> Prism {
    let [u, v] = DexelGrid::cross(axis);
    let grid = stock.grid();
    let mut p = [stock.spec().min_mm, stock.spec().max_mm];
    for (dim, n) in [(u, index % grid.cells[u]), (v, index / grid.cells[u])] {
        p[0][dim] = stock.cell_bound(dim, n);
        p[1][dim] = stock.cell_bound(dim, n + 1);
    }
    p
}

fn axis_stats(stock: &DexelStock, truth: &[Prism]) -> [[f64; 2]; 3] {
    array::from_fn(|axis| {
        let mut total = [0.; 2];
        for (index, ray) in stock.rays(axis).iter().enumerate() {
            add_error(
                &mut total,
                errors(
                    truth,
                    grid_cell(stock, axis, index),
                    axis,
                    ray.certain.as_slice(),
                    ray.possible.as_slice(),
                ),
            );
        }
        total
    })
}

fn direction_at(stock: &DexelStock, point: Vec3, axis: usize) -> Value {
    let [u, v] = DexelGrid::cross(axis);
    let grid = stock.grid();
    let ix = |i: usize| ((point[i] - stock.spec().min_mm[i]) / grid.step_mm[i]).floor() as usize;
    let index = ix(v) * grid.cells[u] + ix(u);
    let cell = grid_cell(stock, axis, index);
    let ray = &stock.rays(axis)[index];
    let contains = |spans: &[[f64; 2]]| {
        spans
            .iter()
            .any(|&[lo, hi]| lo <= point[axis] && point[axis] <= hi)
    };
    let state = if contains(ray.certain.as_slice()) {
        "solid"
    } else if contains(ray.possible.as_slice()) {
        "uncertain"
    } else {
        "empty"
    };
    json!({
        "axis": (["X", "Y", "Z"][axis]),
        "cross_cell": [[cell[0][u], cell[1][u]], [cell[0][v], cell[1][v]]],
        "certain": ray.certain.as_slice(),
        "possible": ray.possible.as_slice(),
        "state": state,
    })
}

fn combined(directions: &[Value; 3]) -> &'static str {
    let any = |state: &str| directions.iter().any(|x| x["state"] == state);
    match (any("empty"), any("solid")) {
        (true, false) => "empty",
        (false, true) => "solid",
        (false, false) => "uncertain",
        (true, true) => "contradiction",
    }
}

fn dexel_audit(stock: &DexelStock, truth: &[Prism]) -> Value {
    let ideal: f64 = truth.iter().map(|&x| volume(x)).sum();
    let per = axis_stats(stock, truth);
    let v = stock.volume();
    assert!(per.iter().flatten().all(|x| *x < EPS), "{per:?}");
    assert!(v.remaining_lower_mm3 <= ideal + EPS && ideal <= v.remaining_upper_mm3 + EPS);
    json!({
        "step_mm": stock.grid().step_mm,
        "intervals": stock.intervals(),
        "ideal_remaining_mm3": ideal,
        "grid_remaining_mm3": v.grids_mm3,
        "aggregate_remaining_mm3": [v.remaining_lower_mm3, v.remaining_upper_mm3],
        "false_solid_and_false_empty_mm3_per_grid": per,
    })
}

fn coupon(label: &str, pitch: f64, first: f64, second: f64, separate: bool) -> Value {
    let blank = [[0.; 3], [8., 6., 3.]];
    let tool = mill(4., 4., false);
    let floor = 1.25;
    assert!(first - 2. < blank[0][1] && second + 2. > blank[1][1]);
    let middle = (first + second) / 2.;
    assert!(second > first);
    let web = second - first > 4.;
    let mut truth = vec![[blank[0], [8., 6., floor]]];
    if web {
        truth.push([[0., first + 2., floor], [8., second - 2., blank[1][2]]]);
    }
    let mut stock = stock_field(blank, pitch);
    let mut dexel = stock_dexel(blank, pitch);
    let mut field_stats = Vec::new();
    let mut ray_stats = Vec::new();
    let mut snapshots = Vec::new();
    let point = [4.31, middle, 1.77];
    let index = |coord: f64, step: f64| (coord / step).floor() as usize;
    let [dx, dy] = stock.cell_widths_mm();
    let [nx, _] = stock.dimensions();
    let i = index(point[0], dx);
    let j = index(point[1], dy);
    let sample_y = [j as f64 * dy, (j + 1) as f64 * dy];
    assert!(sample_y[0] < first + 2. && second - 2. < sample_y[1]);
    assert!(first + 2. < sample_y[1] && sample_y[0] < second - 2.);
    for (n, y) in [first, second].into_iter().enumerate() {
        let stroke = if n == 0 {
            [[-3., y, floor], [11., y, floor]]
        } else {
            [[11., y, floor], [-3., y, floor]]
        };
        let m = motion(
            n as u64 + 1,
            if separate && n == 1 { "other" } else { "same" },
            stroke,
        );
        let start = Instant::now();
        let delta = stock
            .preview_sweep(&tool, &m, 1., SweepOptions::default(), &CANCEL)
            .unwrap();
        stock.apply_delta(&delta).unwrap();
        field_stats.push(json!({
            "preview_plus_apply_us": start.elapsed().as_secs_f64() * 1e6,
            "visited_cells": delta.stats().visited_cells,
            "union_cells": delta.stats().union_cells,
            "changed_cells": delta.stats().changed_cells,
        }));
        let start = Instant::now();
        let delta = dexel
            .preview_sweep(&tool, &m, 1., SweepOptions::default(), &CANCEL)
            .unwrap();
        dexel.apply_delta(&delta).unwrap();
        ray_stats.push(json!({
            "preview_plus_apply_us": start.elapsed().as_secs_f64() * 1e6,
            "visited_rays": delta.stats().visited_rays,
            "changed_rays": delta.stats().changed_rays,
            "clearance_rays": delta.stats().clearance_rays,
        }));
        let h = stock.cells()[j * nx + i];
        let directions = array::from_fn(|axis| direction_at(&dexel, point, axis));
        let field_state = if point[2] <= h.lower_mm {
            "solid"
        } else if point[2] > h.upper_mm {
            "empty"
        } else {
            "uncertain"
        };
        snapshots.push(json!({
            "step": n + 1,
            "height_bounds_mm": [h.lower_mm, h.upper_mm],
            "height_state": field_state,
            "grids": directions,
            "combined_point_state": combined(&directions),
        }));
    }
    let mut field_errors = [0.; 2];
    for (index, cell) in stock.cells().iter().enumerate() {
        let (i, j) = (index % nx, index / nx);
        let prism = [
            [i as f64 * dx, j as f64 * dy, blank[0][2]],
            [(i + 1) as f64 * dx, (j + 1) as f64 * dy, blank[1][2]],
        ];
        add_error(
            &mut field_errors,
            errors(
                &truth,
                prism,
                2,
                &[[blank[0][2], cell.lower_mm]],
                &[[blank[0][2], cell.upper_mm]],
            ),
        );
    }
    assert!(field_errors.iter().all(|x| *x < EPS), "{field_errors:?}");
    let volume = stock.volume();
    json!({
        "case": label,
        "nominal_pitch_mm": pitch,
        "signed_web_mm": second-first-4.,
        "seam_cell_y_mm": sample_y,
        "point_mm": point,
        "point_truth": if web { "solid" } else { "empty" },
        "samples": snapshots,
        "height_work": field_stats,
        "height_remaining_mm3": [volume.remaining_lower_mm3, volume.remaining_upper_mm3],
        "height_false_solid_and_false_empty_mm3": field_errors,
        "dexel_work": ray_stats,
        "dexel": dexel_audit(&dexel, &truth),
    })
}

fn bracket(case: &str, pitch: f64, input: &Value, trim: usize) -> Value {
    let blank: Prism = serde_json::from_value(input["blank_model_mm"].clone()).unwrap();
    let tool = mill(25., 4., true);
    let axes = [Axis::PosZ, Axis::PosY];
    let mut stock = stock_dexel(blank, pitch);
    let mut stages = Vec::new();
    let mut id = 0;
    for (i, axis) in axes.into_iter().enumerate() {
        let program: Vec<Stroke> =
            serde_json::from_value(input["strokes_model_mm"][i].clone()).unwrap();
        let truth: Prism = serde_json::from_value(input["truth_model_mm"][i].clone()).unwrap();
        let rows = program.len() - trim;
        let mut visited = 0;
        let mut changed = 0;
        let mut redundant = 0;
        let start = Instant::now();
        for stroke in program.into_iter().take(rows) {
            id += 1;
            let m = motion(id, if i == 0 { "a0" } else { "a90" }, stroke);
            let d = stock
                .preview_sweep_axis(&tool, &m, 1., axis, SweepOptions::default(), &CANCEL)
                .unwrap();
            stock.apply_delta(&d).unwrap();
            visited += d.stats().visited_rays;
            changed += d.stats().changed_rays;
            redundant = d.stats().changed_rays;
        }
        stages.push(json!({
            "axis": format!("{axis:?}"),
            "rows": rows,
            "sweeps_us": start.elapsed().as_secs_f64() * 1e6,
            "visited_rays": visited,
            "changed_rays": changed,
            "last_row_changed_rays": redundant,
            "dexel": dexel_audit(&stock, &[truth]),
        }));
    }
    json!({"case": case, "nominal_pitch_mm": pitch, "stages": stages})
}

fn main() {
    let coupons = [
        coupon("overlap", 0.5, 0.8, 4.7, false),
        coupon("web", 0.5, 0.8, 4.9, false),
        coupon("tight_overlap", 0.5, 0.8, 4.799, false),
        coupon("overlap_finer_shifted", 0.25, 0.64, 4.54, false),
        coupon("web_finer_shifted", 0.25, 0.58, 4.68, false),
        coupon("overlap_split_operation", 0.5, 0.8, 4.7, true),
    ];
    let bracket_cases = std::env::args().nth(1).map(|path| {
        let input: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        [
            bracket("bracket-all", 0.5, &input, 0),
            bracket("bracket-trimmed", 0.5, &input, 1),
            bracket("bracket-all", 0.25, &input, 0),
            bracket("bracket-trimmed", 0.25, &input, 1),
        ]
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "coupon": coupons,
            "bracket": bracket_cases,
            "camlib_head": "aaf4a6cabe8cd6cae5b4b6370a66211f8659c5bd",
            "ray_size_bytes": std::mem::size_of::<camlib::dexel::Ray>(),
        }))
        .unwrap()
    );
}
