// Offline one-level adapter for the production adaptive pattern.
// Compile in the project shell against the workspace's release dependencies.
use std::{error::Error, fs, io, time::Instant};

use chipwise_camcore::{
    chart::PlaneChart,
    pattern::{Pass, Pattern, PatternCtx},
    pipeline::{CancellationToken, PlanError},
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Point2, Region2, Rigid, Unit3, Vec3,
    plane2d::{Contour2, Seg2, classify_open_edges},
    tolerance::ToleranceBudget,
};
use chipwise_ops_prismatic::{
    adaptive::{Adaptive, AdaptiveSection, LevelFamily, RoughingLevel, RoughingParams},
    facing::CutDirection,
};
use chipwise_toolpath::{MoveKind, OpId};
use serde::{Deserialize, Serialize};

const CHORD_ERROR_MM: f64 = 0.01;

#[derive(Deserialize)]
struct Coupon {
    top: f64,
    depth: f64,
    tool_radius: f64,
    stepover: f64,
    max_engagement_rad: f64,
    section: Section,
}

type Rings = Vec<Vec<[f64; 2]>>;

#[derive(Deserialize)]
struct Section {
    stock_polylines: Rings,
    approach_stock_polylines: Option<Rings>,
    removable_polylines: Rings,
    protected_polylines: Rings,
    centre_domain_polylines: Rings,
    wall_offset_polylines: Rings,
}

struct Level(RoughingLevel, AdaptiveSection);

impl LevelFamily for Level {
    fn levels(
        &self,
        _: &PatternCtx<'_>,
        _: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        Ok(vec![self.0])
    }

    fn section(
        &self,
        _: &PatternCtx<'_>,
        _: RoughingLevel,
        _: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        Ok(self.1.clone())
    }

    fn uses_chart_lift(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Serialize)]
struct Point {
    x: f64,
    y: f64,
    z_chart_depth: f64,
    kind: &'static str,
}

fn point(xy: Point2, depth: f64, kind: MoveKind) -> Point {
    Point {
        x: xy.x,
        y: xy.y,
        z_chart_depth: depth,
        kind: match kind {
            MoveKind::Rapid => "Rapid",
            MoveKind::Lead => "Lead",
            MoveKind::Plunge => "Plunge",
            MoveKind::Ramp => "Ramp",
            MoveKind::Cut => "Cut",
            MoveKind::Link => "Link",
            MoveKind::Retract => "Retract",
        },
    }
}

fn region(rings: Rings) -> Result<Region2, Box<dyn Error>> {
    let mut contours = Vec::new();
    for ring in rings {
        let edges = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .filter(|(a, b)| a != b)
            .map(|(&a, &b)| Seg2::Line {
                from: a.into(),
                to: b.into(),
            })
            .collect();
        contours.push(Contour2::new(edges, true, 0.0)?);
    }
    Ok(Region2::from_contours(contours, 0.0)?)
}

fn append(path: &mut Vec<Point>, points: Vec<Point>, safe: f64) {
    if let Some((&end, &start)) = path.last().zip(points.first())
        && (end.x, end.y, end.z_chart_depth) != (start.x, start.y, start.z_chart_depth)
    {
        path.extend([
            Point {
                z_chart_depth: safe,
                kind: "Retract",
                ..end
            },
            Point {
                z_chart_depth: safe,
                kind: "Rapid",
                ..start
            },
            Point {
                kind: "Lead",
                ..start
            },
        ]);
    }
    path.extend(points);
}

fn flatten(passes: Vec<Pass>, safe: f64) -> Result<Vec<Point>, Box<dyn Error>> {
    let mut points = Vec::new();
    for pass in passes {
        match pass {
            Pass::Poses { samples, .. } => append(
                &mut points,
                samples
                    .into_iter()
                    .map(|p| point(p.tip.truncate(), p.tip.z, p.kind))
                    .collect(),
                safe,
            ),
            Pass::Chart { info, path, .. } => {
                let mut samples = Vec::new();
                let depth = |i| path.depths.as_ref().map_or(info.depth, |z| z[i]);
                for (i, &segment) in path.segments.iter().enumerate() {
                    let pieces = if let Seg2::Arc { from, center, .. } = segment {
                        let radius = from.distance(center);
                        let step = 2.0 * (1.0 - (CHORD_ERROR_MM / radius).min(0.5)).acos();
                        (segment.sweep().abs() / step).ceil().max(1.0) as usize
                    } else {
                        1
                    };
                    if i == 0 {
                        samples.push(point(segment.from(), depth(i), info.kind));
                    }
                    let kind = path
                        .intent
                        .as_ref()
                        .and_then(|p| p[i].kind)
                        .unwrap_or(info.kind);
                    for j in 1..=pieces {
                        let f = j as f64 / pieces as f64;
                        let z = depth(i) + f * (depth(i + 1) - depth(i));
                        samples.push(point(segment.point_at(f), z, kind));
                    }
                }
                append(&mut points, samples, safe);
            }
            Pass::Guide { .. } => return Err("unexpected guide in adaptive coupon".into()),
        }
    }
    Ok(points)
}

fn run(input: &str) -> Result<(), Box<dyn Error>> {
    let coupon: Coupon = serde_json::from_str(&fs::read_to_string(input)?)?;
    let source = coupon.section;
    let stock = region(source.stock_polylines).map_err(|e| format!("stock: {e}"))?;
    let removable = region(source.removable_polylines).map_err(|e| format!("removable: {e}"))?;
    let tolerance = ToleranceBudget::roughing();
    let edges = classify_open_edges(&removable, &stock, tolerance.total())?;
    let level = Level(
        RoughingLevel {
            top: coupon.top,
            depth: coupon.depth,
        },
        AdaptiveSection {
            stock,
            approach_stock: source.approach_stock_polylines.map(region).transpose()?,
            removable,
            centre_domain: region(source.centre_domain_polylines)
                .map_err(|e| format!("centre domain: {e}"))?,
            edges,
            protected: region(source.protected_polylines).map_err(|e| format!("protected: {e}"))?,
            wall_offset: region(source.wall_offset_polylines)
                .map_err(|e| format!("wall offset: {e}"))?,
        },
    );
    let radius = coupon.tool_radius;
    let cutter = Cutter::new(
        CutterShape::Flat {
            diameter: 2.0 * radius,
        },
        (coupon.top - coupon.depth).max(4.0 * radius),
    )?;
    let chart = PlaneChart::new(Rigid::from_axes(Vec3::ZERO, Unit3::X, Unit3::Y, 0.0)?);
    let ctx = PatternCtx {
        op: &OpId("coupon".into()),
        chart: &chart,
        region: None,
        cutter: &cutter,
        tolerance: &tolerance,
        stock: None,
        depth: coupon.depth,
        cancellation: &CancellationToken::default(),
    };
    let strategy = Adaptive {
        params: RoughingParams {
            floor: coupon.depth,
            stepdown: coupon.top - coupon.depth,
            stepover: coupon.stepover,
            radial_allowance: 0.0,
            bottom_allowance: 0.0,
            max_engagement: coupon.max_engagement_rad,
            cut_direction: CutDirection::Climb,
        },
        levels: &level,
        feed_mm_min: 3_000.0,
        entry_feed_mm_min: 714.0,
    };
    let started = Instant::now();
    let passes = strategy.generate(&ctx)?;
    let elapsed = started.elapsed();
    let before_path = flatten(passes, coupon.top + radius)?;
    serde_json::to_writer(
        io::stdout().lock(),
        &serde_json::json!({
            "kernel_level_ms": elapsed.as_secs_f64() * 1_000.0,
            "before_path": before_path,
        }),
    )?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let input = std::env::args().nth(1).ok_or("supply one coupon dump")?;
    run(&input)
}
