use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use super::*;
use crate::{
    clearance::PostedModel,
    section::{Level, bounds, segments},
};

const COUPONS: [&str; 2] = ["d-off-centre-rectangle", "o-boss-bridge"];

struct TwinFiles(PathBuf);

impl TwinFiles {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("s5-departure-{}-{unique}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TwinFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Swath {
    back: Point,
    forward: Point,
    direction: Point,
    first: Point,
    end: Point,
    target: Point,
    continuation: Point,
}

impl Swath {
    fn find(level: &Level, domain: &TravelDomain) -> Self {
        let r = level.tool_radius;
        let [lo, hi] = bounds(&level.section.centre_domain_polylines)
            .map(|(lo, hi)| [lo, hi])
            .unwrap();
        let (a, b) = segments(&level.section.stock_polylines).next().unwrap();
        let along = unit(sub(b, a));
        let across = left(along);
        let pitch = r / 4.0;
        let nx = ((hi[0] - lo[0]) / pitch).ceil() as usize;
        let ny = ((hi[1] - lo[1]) / pitch).ceil() as usize;
        for u in [along, across, scale(along, -1.0), scale(across, -1.0)] {
            for ix in 0..nx {
                for iy in 0..ny {
                    let back = add(lo, [ix as f64 * pitch, iy as f64 * pitch]);
                    let along = |part| add(back, scale(u, part * r));
                    let forward = along(1.8);
                    let first = along(1.4);
                    let end = along(2.15);
                    let target = along(0.55);
                    let continuation = along(0.65);
                    let side = scale(left(u), r / 7.0);
                    if domain.legal(back, end)
                        && domain.legal(add(back, side), add(forward, side))
                        && domain.legal(sub(back, side), sub(forward, side))
                    {
                        return Self {
                            back,
                            forward,
                            direction: u,
                            first,
                            end,
                            target,
                            continuation,
                        };
                    }
                }
            }
        }
        panic!("no legal floor swath found in test section")
    }
}

fn check_transfer(level: &Level) {
    let r = level.tool_radius;
    let depth = level.depth;
    let (lo, hi) = bounds(&level.section.stock_polylines).unwrap();
    let model = PostedModel {
        cut_feed_mm_min: r * 1_000.0,
        entry_feed_mm_min: r * 200.0,
        flute_length_mm: 2.0 * r,
        blank_min: [lo[0], lo[1], depth - r],
        blank_max: [hi[0], hi[1], level.top],
    };
    let domain = TravelDomain::new(&level.section, r);
    let lane = Swath::find(level, &domain);
    let cut = |p| at(p, depth, MoveKind::Cut);
    let mut stock = ClearedColumns::new(level, model).unwrap();
    let pass = [cut(lane.first), cut(lane.forward), cut(lane.end)];
    let original = [
        pass[0],
        pass[1],
        pass[2],
        at(lane.end, level.top + r, MoveKind::Retract),
        at(lane.target, level.top + r, MoveKind::Rapid),
        at(lane.target, depth, MoveKind::Plunge),
        cut(lane.continuation),
    ];
    let mut section = SectionTravelStock::new(level, &original).unwrap();

    // The two setup rails are already cut before the pass under test. The
    // pass advances past their ends, leaving its tip at the edge of the swath.
    let offset = scale(left(lane.direction), r / 7.0);
    let mut stamp = |a, b| {
        stock.stamp(a, b);
        section.stamp(a, b);
    };
    for side in [offset, scale(offset, -1.0)] {
        stamp(cut(add(lane.back, side)), cut(add(lane.forward, side)));
    }
    stamp(pass[0], pass[1]);
    stamp(pass[1], pass[2]);

    assert!(stock.clear_link(lane.first, lane.target, depth));
    assert!(section.clear(lane.first, lane.target));
    assert!(!stock.clear_link(lane.end, lane.end, depth));
    let sweeps_before = stock.sweep_count();

    // A cut outside a pass tag may not be retraced. Leave the scheduled
    // lift available to the linker.
    let mut output = pass.to_vec();
    let mut cursor = output.len() - 1;
    let mut section = Some(section);
    assert!(
        connect(
            &original,
            pass.len(),
            &mut output,
            &stock,
            &domain,
            &mut section,
            &mut cursor,
            r,
            || 0,
        )
        .is_none(),
    );
    assert_eq!(output.len(), pass.len());
    let fallback = lifted_path(
        pass[2],
        at(lane.target, depth, MoveKind::Link),
        &stock,
        level.top + r,
        [lane.target],
    );
    assert_eq!(
        fallback
            .iter()
            .filter(|p| p.kind == MoveKind::Retract)
            .count(),
        1
    );

    // The same transfer with both cut chords belonging to this pass can
    // retrace to the bank and feed across without a lift.
    let transfer = connect(
        &original,
        pass.len(),
        &mut output,
        &stock,
        &domain,
        &mut section,
        &mut cursor,
        r,
        || pass.len() - 1,
    )
    .expect("certified same-pass retrace");
    assert_eq!(transfer.next, original.len() - 1);
    assert_eq!(stock.sweep_count(), sweeps_before);
    let retraced = transfer.nominal_chords.len();
    assert!((1..pass.len()).contains(&retraced));
    let own_retrace_mm = pass
        .windows(2)
        .rev()
        .take(retraced)
        .map(|chord| distance(chord[0].xy(), chord[1].xy()))
        .sum::<f64>();
    assert_eq!(transfer.receipt.retrace_mm, own_retrace_mm);
    assert_eq!(transfer.receipt.approach_mm, 0.0);
    assert_eq!(transfer.receipt.roll_off_mm, 0.0);
    assert_eq!(output.last().unwrap().xy(), lane.target);
    let section = section.unwrap();
    for (index, chord) in output.windows(2).enumerate().skip(pass.len() - 1) {
        let [a, b] = [chord[0].xy(), chord[1].xy()];
        assert!(domain.legal(a, b));
        assert_eq!(chord[1].kind, MoveKind::Link);
        if transfer.nominal_chords.contains(&(index + 1)) {
            let reverse = pass.len() - 2 - (index - (pass.len() - 1));
            assert_eq!([a, b], [pass[reverse + 1].xy(), pass[reverse].xy()]);
            assert!(stock.retraces_cut(a, b, depth));
            assert!(section.fed_travel_clear_at_true_radius(a, b));
        } else {
            assert!(stock.clear_link(a, b, depth));
            assert!(section.clear(a, b));
        }
    }
    println!(
        "lifts 1 → 0, retrace 1 ({} chords, {:.6} mm), removal-free proof passed",
        retraced,
        transfer.receipt.retrace_mm,
    );
}

#[test]
fn posted_departure_retraces_one_pass_on_each_d_and_o_twin() {
    let scratch = TwinFiles::new();
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("coupons/run16");
    for coupon in COUPONS {
        let base = corpus.join(coupon);
        let variants = scratch.0.join(coupon);
        crate::coupons::run(&["twins".into(), base.clone(), variants.clone()]).unwrap();
        for (variant, folder) in std::iter::once(("base", base)).chain(
            [
                "rotate",
                "shift",
                "mirror",
                "double",
                "wall-plus",
                "wall-minus",
                "dump",
            ]
            .into_iter()
            .map(|name| (name, variants.join(name))),
        ) {
            let level = crate::read_level(0, &folder.join("level-0.json"))
                .unwrap()
                .level;
            print!("{coupon} {variant}: ");
            check_transfer(&level);
        }
    }
}
