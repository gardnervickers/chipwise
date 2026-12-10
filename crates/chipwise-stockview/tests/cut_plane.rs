mod support;

use chipwise_geom::{Aabb2, Containment, Point3, Unit3, Vec3};
use chipwise_stockview::{AnalyticStock, CommitOptions, DexelStock, StockBlank, StockView};
use support::*;

const PITCH: f64 = 0.14;

/// A 20 mm square blank with a 12 mm square faced down to `depth` by a flat
/// cutter, committed the way the prepared audit commits accepted legs.
fn faced(depth: f64) -> std::sync::Arc<dyn StockView> {
    let blank = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 10.0))),
        settings(PITCH),
    )
    .unwrap();
    let tools = table(&[("flat", flat(3.0, 8.0))]);
    let rows = raster(
        p(7.0, 7.0, depth),
        Vec3::new(6.0, 0.0, 0.0),
        Vec3::new(0.0, 6.0, 0.0),
        7,
    );
    blank
        .commit_prepared(
            &path("face", "flat", vec![lines(Unit3::Z, &rows)]),
            &tools,
            CommitOptions::default(),
        )
        .unwrap()
}

fn window() -> Aabb2 {
    // Inside the faced square, clear of its rounded corners.
    rect(q(6.0, 6.0), q(14.0, 14.0))
}

/// Depths that fall in the upper and the lower half of a ray cell, and on a
/// cell boundary. The upper half is where a read at the cut plane sees the
/// whole floor as standing.
const DEPTHS: [f64; 5] = [7.0486, 6.9792, 7.0, 6.5, 5.03];

#[test]
fn a_cut_plane_is_read_one_sampling_error_above_it() {
    for depth in DEPTHS {
        let stock = faced(depth);
        let lift = stock.sampling_error();
        assert_eq!(lift, native_pitch() / 2.0_f64.sqrt());
        let frame = xy(depth + lift);
        let at = stock.section(&frame, Some(window()), 0.1).unwrap();
        assert_eq!(at.region.area(), 0.0, "section at depth {depth}");
        let above = stock.section_above(&frame, Some(window()), 0.1).unwrap();
        assert_eq!(above.region.area(), 0.0, "section above depth {depth}");
    }
}

#[test]
fn stock_above_an_uncut_plane_is_read_at_the_plane() {
    for depth in DEPTHS {
        let stock = faced(depth);
        // Below the faced floor everything still stands.
        let below = stock
            .section_above(&xy(depth - 1.0), Some(window()), 0.1)
            .unwrap();
        check(below.region.area(), 64.0, 0.05);
        // Beside it, the uncut rim stands above the cut plane.
        let rim = rect(q(0.0, 0.0), q(20.0, 3.0));
        let frame = xy(depth + stock.sampling_error());
        let standing = stock.section_above(&frame, Some(rim), 0.1).unwrap();
        check(standing.region.area(), 60.0, 0.05);
    }
}

#[test]
fn a_clipped_read_matches_the_whole_one_inside_the_window() {
    let stock = faced(6.9792);
    let frame = xy(6.9792 + stock.sampling_error());
    let corner = rect(q(1.0, 1.0), q(9.0, 9.0));
    let clipped = stock.section_above(&frame, Some(corner), 0.1).unwrap();
    let whole = stock.section_above(&frame, None, 0.1).unwrap();
    let mut inside = 0.0;
    let mut differing = 0;
    for i in 0..80 {
        for j in 0..80 {
            let point = q(1.05 + 0.1 * i as f64, 1.05 + 0.1 * j as f64);
            let [a, b] =
                [&clipped, &whole].map(|s| s.region.contains(point, 1e-9) == Containment::Inside);
            inside += f64::from(u8::from(a)) * 0.01;
            differing += usize::from(a != b);
        }
    }
    assert_eq!(differing, 0);
    check(inside, clipped.region.area(), 0.5);
    assert!(
        stock
            .section_above(&frame, Some(rect(q(30.0, 30.0), q(31.0, 31.0))), 0.1)
            .unwrap()
            .region
            .components()
            .is_empty()
    );
}

#[test]
fn an_exact_blank_has_no_sampling_error() {
    let blank = AnalyticStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 10.0))),
        0.01,
    )
    .unwrap();
    assert_eq!(blank.sampling_error(), 0.0);
    let clipped = blank
        .section_above(&xy(5.0), Some(rect(q(-5.0, 2.0), q(5.0, 4.0))), 0.1)
        .unwrap();
    check(clipped.region.area(), 10.0, 1e-6);
}

/// The coarsest native pitch: 20 mm at 0.14 mm rounds up to 143 cells and
/// 10 mm to 72.
fn native_pitch() -> f64 {
    (20.0_f64 / 143.0).max(10.0 / 72.0)
}

/// A plane whose normal is a ray direction is read exactly along that
/// direction, with no lift: nothing stands above a floor the stock was cut
/// to, and a skim thinner than half a cell still does.
#[test]
fn stock_above_an_axis_aligned_plane_is_read_exactly_on_the_rays() {
    for depth in DEPTHS {
        let stock = faced(depth);
        let above = |z: f64| {
            stock
                .section_above(&xy(z), Some(window()), 0.1)
                .unwrap()
                .region
                .area()
        };
        // At the cut plane itself, at any alignment with the grid.
        assert_eq!(above(depth), 0.0, "at the floor, depth {depth}");
        // A plane 0.03 mm below the floor has a 0.03 mm skim over all of it.
        check(above(depth - 0.03), 64.0, 0.05);
        check(above(depth - 1e-6), 64.0, 0.05);
        // And nothing stands above a plane just over the floor.
        assert_eq!(above(depth + 0.03), 0.0, "above the floor, depth {depth}");
    }
}

/// The same read along a horizontal ray direction: a wall faced back in X.
#[test]
fn the_exact_read_holds_along_every_ray_direction() {
    let blank = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 10.0))),
        settings(PITCH),
    )
    .unwrap();
    // The tool lies along +X and faces the X20 side back to X 17.0486.
    let wall = 17.0486;
    let tools = table(&[("flat", flat(6.0, 8.0))]);
    let rows = [p(wall, -8.0, 5.0), p(wall, 28.0, 5.0)];
    let cut = blank
        .commit(
            &path("side", "flat", vec![lines(Unit3::X, &rows)]),
            &tools,
            CommitOptions::default(),
        )
        .unwrap();
    // A chart whose normal is +X: chart X is part Y, chart Y is part Z.
    let facing_x = |x: f64| plane(p(x, 0.0, 0.0), Unit3::Y, Unit3::Z);
    let strip = rect(q(2.0, 2.0), q(18.0, 8.0));
    let above = |x: f64| {
        cut.section_above(&facing_x(x), Some(strip), 0.1)
            .unwrap()
            .region
            .area()
    };
    assert_eq!(above(wall), 0.0);
    check(above(wall - 0.03), 96.0, 0.05);
    assert_eq!(above(wall + 0.03), 0.0);
}

/// The same 12 mm square pocket as [faced], 3 mm deep, as a snapshot.
fn pocketed() -> DexelStock {
    let blank = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(20.0, 20.0, 10.0))),
        settings(PITCH),
    )
    .unwrap();
    let tools = table(&[("flat", flat(3.0, 8.0))]);
    let rows = raster(
        p(7.0, 7.0, 7.0),
        Vec3::new(6.0, 0.0, 0.0),
        Vec3::new(0.0, 6.0, 0.0),
        7,
    );
    commit(
        &blank,
        &path("pocket", "flat", vec![lines(Unit3::Z, &rows)]),
        &tools,
    )
}

#[test]
fn extents_inside_a_box_stop_at_the_faces_a_cut_left() {
    let stock = pocketed();
    assert_eq!(
        stock.material_extents(),
        Some(([0.0; 3], [20.0, 20.0, 10.0]))
    );
    // Beside the pocket and above its floor, the stock ends at the wall the
    // 3 mm radius cutter left at X4: a row of arcs where each pass stopped,
    // 6/7 mm apart, standing proud of X4 by their cusp height.
    let (min, max) = stock
        .material_extents_in([0.0, 8.0, 8.0], [10.0, 12.0, 10.0])
        .unwrap();
    assert_eq!(min, [0.0, 8.0, 8.0]);
    let cusp = 3.0 - (9.0 - (3.0_f64 / 7.0).powi(2)).sqrt();
    assert!(max[0] > 4.0 && max[0] <= 4.0 + cusp + 1e-9, "{max:?}");
    assert_eq!([max[1], max[2]], [12.0, 10.0]);
    // Inside the pocket there is none.
    assert_eq!(
        stock.material_extents_in([7.0, 7.0, 8.0], [13.0, 13.0, 10.0]),
        None
    );
    // Under its floor the block is whole.
    assert_eq!(
        stock.material_extents_in([7.0, 7.0, 0.0], [13.0, 13.0, 6.0]),
        Some(([7.0, 7.0, 0.0], [13.0, 13.0, 6.0]))
    );
}

/// The section's boundary is found in parallel; its points, and the order
/// its loops are traced in, do not depend on the thread count.
#[test]
fn a_section_above_does_not_depend_on_the_thread_count() {
    let section = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        // A fresh snapshot each time, so no answer comes from its cache.
        pool.install(|| {
            let above = pocketed().section_above(&xy(7.5), None, 0.1).unwrap();
            format!("{:?}", above.region)
        })
    };
    let one = section(1);
    assert!(one.len() > 1000, "{one}");
    assert_eq!(section(5), one);
}
