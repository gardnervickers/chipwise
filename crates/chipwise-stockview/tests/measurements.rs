mod support;

use chipwise_geom::{Point3, Unit3};
use chipwise_stockview::{
    CommitOptions, CylinderChart, DexelStock, EngagementDensity, Grid2, Pose, StockBlank,
    StockView, measure, measure::Engage,
};
use rayon::ThreadPoolBuilder;
use std::{hint::black_box, process::Command, time::Instant};
use support::*;

fn timed<T>(label: &str, action: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let result = action();
    println!("{label}: {:.3} ms", started.elapsed().as_secs_f64() * 1e3);
    result
}

fn load() {
    if let Ok(output) = Command::new("uptime").output() {
        println!("{}", String::from_utf8_lossy(&output.stdout).trim());
    }
}

fn measure_errors() {
    println!(
        "pitch  pocket_mm  ball_width_mm  height_mm  tilt_mm  groove_mm  rotary_flat_mm  wall_deg  grazing_floor_deg  ap_mm"
    );
    for h in [0.4, 0.2, 0.1, 0.05] {
        let stock = prism(h);
        let level = stock
            .section(&xy(5.25), Some(rect(q(2.0, 2.0), q(13.0, 12.0))), h * 0.5)
            .unwrap();
        let pocket = level.region.components()[0].holes[0]
            .segments()
            .iter()
            .flat_map(|s| [s.from(), s.point_at(0.5)])
            .map(|p| {
                let nearest = p.clamp(q(4.0, 4.0), q(10.0, 10.0));
                (p.distance(nearest) - 1.0).abs()
            })
            .fold(0.0, f64::max);
        let mut slot: f64 = 0.0;
        for d in [0.35, 0.85, 1.45] {
            let level = stock
                .section(
                    &xy(5.0 + d),
                    Some(rect(q(17.0, 2.5), q(20.0, 7.5))),
                    h * 0.5,
                )
                .unwrap();
            let lower = level
                .region
                .components()
                .iter()
                .map(|c| c.outer.bounds().max.y)
                .fold(f64::INFINITY, f64::min);
            let upper = level
                .region
                .components()
                .iter()
                .map(|c| c.outer.bounds().min.y)
                .fold(f64::NEG_INFINITY, f64::max);
            slot = slot.max((upper - lower - 2.0 * (3.0_f64 * d - d * d).sqrt()).abs());
        }
        let mut height: f64 = 0.0;
        for dy in [-1.2, -0.9, -0.45, 0.0, 0.45, 0.9, 1.2] {
            let grid = Grid2::new(rect(q(18.99, 4.99 + dy), q(19.01, 5.01 + dy)), [1, 1]).unwrap();
            let actual = stock.heightfield(&xy(0.0), grid).unwrap().heights_mm[0].unwrap();
            height = height.max((actual - (6.5 - (2.25_f64 - dy * dy).sqrt())).abs());
        }
        let (_, y) = tilted();
        let tilted_frame = plane(p(16.0, 12.0, 5.0), Unit3::X, axis(y));
        let grid = Grid2::new(rect(q(3.99, -0.01), q(4.01, 0.01)), [1, 1]).unwrap();
        let tilt = stock.heightfield(&tilted_frame, grid).unwrap().heights_mm[0]
            .unwrap()
            .abs();
        let rotary = rotary(h);
        let chart = CylinderChart::new(Point3::ZERO, Unit3::X, Point3::Z, 4.6).unwrap();
        let section =
            measure::cylinder_section(&rotary, &chart, Some([-6.5, 6.5]), h * 0.5).unwrap();
        let groove = section
            .components
            .iter()
            .flat_map(|c| &c.boundaries)
            .filter(|l| l.winding != 0 && l.points[0].x.abs() < 2.0)
            .flat_map(|l| &l.points)
            .map(|p| (p.x.abs() - 1.0).abs())
            .fold(0.0, f64::max);
        let chord = rotary
            .section(&plane(p(4.5, 0.0, 0.0), Unit3::Y, Unit3::Z), None, h * 0.5)
            .unwrap();
        let rotary_flat = (chord.region.bounds().max.y - 4.2).abs();
        let immersion = DexelStock::new(
            StockBlank::Box(bounds(p(-8.0, -6.0, -2.0), p(12.0, 6.0, 1.03))),
            settings(h),
        )
        .unwrap();
        let clear = table(&[("wide", flat(3.0, 4.0))]);
        let expose = |z| {
            commit(
                &immersion,
                &path(
                    "expose wall",
                    "wide",
                    vec![lines(Unit3::Z, &[p(-12.0, -1.75, z), p(16.0, -1.75, z)])],
                ),
                &clear,
            )
        };
        let tool = flat(2.0, 3.0);
        let density = EngagementDensity {
            angular_samples: 144,
            axial_step_mm: 0.05,
            path_step_mm: None,
        };
        let evaluate = |z| {
            expose(z)
                .engagement(
                    tool.cutter().profile(),
                    Pose {
                        tip: Point3::ZERO,
                        axis: Unit3::Z,
                    },
                    Unit3::X,
                    density,
                )
                .unwrap()
        };
        let well_resolved = evaluate(-0.4);
        let grazing = evaluate(0.0);
        let ae = |a: f64| (a - (1.25_f64 / 2.0).acos()).to_degrees().abs();
        let angle = ae(well_resolved.max_angle_rad);
        let grazing_angle = ae(grazing.max_angle_rad);
        let ap = (well_resolved.ap_mm - 1.03).abs();
        println!(
            "{h:5.2} {pocket:10.5} {slot:14.5} {height:10.5} {tilt:8.5} {groove:10.5} {rotary_flat:14.5} {angle:8.4} {grazing_angle:18.4} {ap:6.4}"
        );
    }
}

fn measure_costs() {
    let b = mold().bounds();
    let blank = timed("mold-size stock setup at 0.2", || {
        DexelStock::new(StockBlank::Box(b), settings(0.2)).unwrap()
    });
    let tool = flat(1.5, 4.0);
    let tools = table(&[("flat", tool.clone())]);
    let passes = raster(
        p(-51.0, -30.0, 33.0),
        p(102.0, 0.0, 0.0),
        p(0.0, 60.0, 0.0),
        50,
    );
    let op = path(
        "mold size operation",
        "flat",
        vec![lines(Unit3::Z, &passes)],
    );
    println!(
        "mold dimensions {:?}; op moves {}",
        b.extent().to_array(),
        passes.len() - 1
    );
    let stock = timed("mold 2.5D operation", || commit(&blank, &op, &tools));
    let strokes: Vec<_> = (0..=20)
        .map(|i| p(-10.0 + f64::from(i), 32.0, 34.5))
        .collect();
    let candidate = path(
        "mold 20-move candidate",
        "flat",
        vec![lines(Unit3::Z, &strokes)],
    );
    timed("mold candidate commit, 20 moves", || {
        black_box(commit(&stock, &candidate, &tools));
    });
    let grid = Grid2::from_pitch(rect(b.min.truncate(), b.max.truncate()), 0.2).unwrap();
    let frame = xy(33.6 + 0.1 * 4.0);
    for i in 0..5 {
        let frame = xy(33.6 + 0.1 * f64::from(i));
        let section = timed("mold Z-up section (cold)", || {
            stock.section(&frame, None, 0.2).unwrap()
        });
        black_box(section);
    }
    timed("mold Z-up section (cached)", || {
        stock.section(&frame, None, 0.2).unwrap()
    });
    let clip = rect(q(-16.0, 21.0), q(16.0, 37.0));
    for i in 0..5 {
        let frame = xy(33.6 + 0.1 * f64::from(i));
        timed("mold Z-up section (cold, clipped 32 x 16)", || {
            black_box(stock.section(&frame, Some(clip), 0.2).unwrap());
        });
    }
    let chart = CylinderChart::new(p(0.0, 0.0, 15.0), Unit3::X, Point3::Z, 18.0).unwrap();
    timed("mold cylinder section (cold)", || {
        measure::cylinder_section(&stock, &chart, None, 0.2).unwrap()
    });
    timed("mold heightfield (cold)", || {
        stock.heightfield(&xy(0.0), grid).unwrap()
    });
    timed("mold drop field (cold)", || {
        measure::drop_field(&stock, &xy(0.0), grid, tool.cutter().profile(), 0.05).unwrap()
    });
    let started = Instant::now();
    let count = 1000;
    for i in 0..count {
        let pose = Pose {
            tip: p(-30.0 + 0.06 * f64::from(i), 30.1, 33.0),
            axis: Unit3::Z,
        };
        black_box(
            stock
                .engagement(
                    tool.cutter().profile(),
                    pose,
                    Unit3::X,
                    EngagementDensity::default(),
                )
                .unwrap(),
        );
    }
    println!(
        "mold static engagement (default): {:.3} us/sample",
        started.elapsed().as_secs_f64() * 1e6 / f64::from(count)
    );
    let profiled = timed("mold operation including timed engagement", || {
        blank
            .commit_with_engagement(
                &op,
                &tools,
                CommitOptions::default(),
                EngagementDensity::default(),
            )
            .unwrap()
    });
    println!("{} chronological engagement poses", profiled.1.len());
    drop(profiled);
    drop(blank);

    let blank = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(26.0, 16.0, 8.0))),
        settings(0.2),
    )
    .unwrap();
    // Divide straight cutting reaches into short moves with the same tool
    // and feed throughout. Every group starts at the previous group's end.
    let passes = raster(p(2.0, 2.0, 4.0), p(22.0, 0.0, 0.0), p(0.0, 12.0, 0.0), 100);
    let nodes: Vec<_> = passes
        .windows(2)
        .enumerate()
        .flat_map(|(i, pair)| {
            let n = if i % 2 == 0 { 40 } else { 1 };
            (0..n).map(move |j| pair[0].lerp(pair[1], j as f64 / n as f64))
        })
        .chain(passes.last().copied())
        .take(4001)
        .collect();
    let single = timed("coupon one commit, 4000 moves", || {
        commit(
            &blank,
            &path("batch", "flat", vec![lines(Unit3::Z, &nodes)]),
            &tools,
        )
    });
    let chain = timed("coupon 200 commits, 20 moves each", || {
        (0..200).fold(blank, |stock, i| {
            commit(
                &stock,
                &path(
                    "increment",
                    "flat",
                    vec![lines(Unit3::Z, &nodes[i * 20..=i * 20 + 20])],
                ),
                &tools,
            )
        })
    });
    assert_eq!(
        single.remaining_mm3().to_bits(),
        chain.remaining_mm3().to_bits()
    );
}

#[test]
#[ignore = "release timing and spacing study"]
fn spacing_and_timing() {
    #[cfg(debug_assertions)]
    eprintln!("Use --release for representative timings");
    const THREADS: usize = 4;
    println!("Rayon threads: {THREADS}");
    load();
    ThreadPoolBuilder::new()
        .num_threads(THREADS)
        .build()
        .unwrap()
        .install(|| {
            let start = Instant::now();
            measure_errors();
            println!("spacing sweep: {:.2} s", start.elapsed().as_secs_f64());
            load();
            measure_costs();
        });
    load();
}
