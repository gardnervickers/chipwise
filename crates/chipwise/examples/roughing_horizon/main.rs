//! Independent replay of extruded cuts from docs/research/roughing-horizon.
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Aabb3, Curve3, Point3, Unit3};
use chipwise_stockview::{
    BandResolution, CommitOptions, EngagementDensity, ToolTable, box_snapshot,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
use serde::Deserialize;
use std::io::{self, BufRead};

#[derive(Deserialize)]
struct Case {
    name: String,
    methods: String,
    profile: Vec<usize>,
    open: bool,
    length: f64,
    rapid: f64,
    strokes: Vec<[f64; 2]>,
}

fn path(case: &Case, tool: ToolId) -> Toolpath {
    let mut y = -4.;
    let home = Point3::new(case.profile.len() as f64 / 2., y, 2.);
    let mut tip = home;
    let mut moves = vec![];
    let mut travel = |to, kind| {
        if tip != to {
            moves.push(Move {
                curve: Curve3::line(tip, to).unwrap(),
                kind,
                feed: if kind == MoveKind::Rapid {
                    Feed::Rapid
                } else {
                    Feed::PerMinute(600.)
                },
                tag: Default::default(),
            });
            tip = to;
        }
    };
    for &[x, depth] in &case.strokes {
        travel(Point3::new(x, y, -depth), MoveKind::Rapid);
        y = case.length - y;
        travel(Point3::new(x, y, -depth), MoveKind::Cut);
    }
    travel(Point3::new(home.x, y, home.z), MoveKind::Rapid);
    travel(home, MoveKind::Rapid);
    Toolpath {
        op: OpId("horizon".into()),
        tool,
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        }],
        tolerance: Default::default(),
    }
}

fn replay(case: &Case, pitch: f64) {
    let id = ToolId("flat".into());
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Flat { diameter: 6. }, 8.).unwrap(),
        AssemblyGeometry {
            stickout: 10.,
            shank_diameter: 6.,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let mut tools = ToolTable::new();
    tools.insert(id.clone(), assembly);
    let job = path(case, id);
    let width = case.profile.len() as i32;
    let depth = *case.profile.iter().max().unwrap() as i32;
    let x0 = if case.open { 0 } else { -2 };
    let bounds = Aabb3 {
        min: Point3::new(x0 as f64, 0., -(depth as f64) - 2.),
        max: Point3::new(width as f64 + 2., case.length, 0.),
    };
    let start = box_snapshot(bounds, pitch).unwrap();
    assert_eq!(start.spacing_mm(), Some([pitch; 3]));
    let opts = CommitOptions {
        rapid_mm_min: case.rapid,
        ..Default::default()
    };
    let density = EngagementDensity {
        angular_samples: 144,
        axial_step_mm: 0.125,
        path_step_mm: Some(0.5),
    };
    let (end, samples) = start
        .commit_with_engagement(&job, &tools, opts, density, None)
        .unwrap();
    let (comparison, contacts) = start.commit_with_contacts(&job, &tools, opts).unwrap();
    assert!(end.material_fingerprint().is_some());
    assert_eq!(
        comparison.material_fingerprint(),
        end.material_fingerprint()
    );
    let mut unresolved = 0;
    let mut peaks = vec![0.0_f64; case.strokes.len()];
    for s in samples {
        let mut area = 0.;
        for b in s.engagement.bands {
            let span = b.axial_mm[1] - b.axial_mm[0];
            if span == 0. || b.angles.is_empty() {
                continue;
            }
            if b.resolution == BandResolution::Unresolved {
                unresolved += 1;
            }
            let arc: f64 = b.angles.iter().map(|a| a.end_rad - a.start_rad).sum();
            area += span * b.radius_mm * arc;
        }
        peaks[s.item / 2] = peaks[s.item / 2].max(area);
    }
    assert!(peaks.iter().all(|p| *p > 0.));
    let (mut excess, mut blocked, mut missing, mut count) = (0, 0, 0, 0);
    // Check both sides of every integral boundary, including the two end faces.
    for x in x0 * 4..(width + 2) * 4 {
        for z in 0..(depth + 2) * 4 {
            // Continuous access by connected width at a fixed depth,
            // independent of the set-cover lattice and selected strokes.
            let strip = x.div_euclid(4);
            let goal =
                |i: i32| (0..width).contains(&i) && case.profile[i as usize] > (z / 4) as usize;
            let mut left = strip;
            let mut right = strip;
            while goal(left - 1) {
                left -= 1;
            }
            while goal(right) {
                right += 1;
            }
            let accessible = right - left >= 6 || (left == 0 && case.open);
            for y in 0..(case.length * 4.) as i32 {
                let mid = |i: i32| (i as f64 + 0.5) / 4.;
                let p = Point3::new(mid(x), mid(y), -mid(z));
                match (end.occupied(p).unwrap().inside, goal(strip), accessible) {
                    (true, true, false) => blocked += 1,
                    (true, true, true) => excess += 1,
                    (false, false, _) | (false, true, false) => missing += 1,
                    _ => {}
                }
                count += 1;
            }
        }
    }
    let peak = peaks.iter().copied().fold(0.0, f64::max);
    let values = peaks
        .iter()
        .map(|a| format!("{a:.4}"))
        .collect::<Vec<_>>()
        .join(" ");
    println!(
        "{},{},{pitch},{:.6},{count},{excess},{blocked},{missing},{},{unresolved},{peak:.4},{values}",
        case.name,
        case.methods,
        end.clock_s().unwrap(),
        contacts.len()
    );
}

fn main() {
    println!(
        "case,methods,pitch_mm,clock_s,witnesses,excess,blocked,missing,contacts,unresolved_rings,peak_mm2,per_stroke_mm2"
    );
    for line in io::stdin().lock().lines() {
        let case: Case = serde_json::from_str(&line.unwrap()).unwrap();
        for pitch in [0.125, 0.0625] {
            replay(&case, pitch);
        }
    }
}
