//! Chart passes for helical boring and internal thread milling.

use std::f64::consts::TAU;

use chipwise_camcore::{
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent},
    pipeline::{OpInput, PlanEnv, PlanError, Stage},
};
use chipwise_geom::{Aabb3, ChartPoint, Point2, Vec2, Vec3, plane2d::Seg2};
use chipwise_stockview::{Region, StockBlank};
use chipwise_toolpath::MoveKind;
use chipwise_trig::{hypot, sin_cos};

use super::{BoreOrbits, Cut, CutMode, invalid};

mod thread;

const MAX_SEGMENTS: usize = 100_000;

pub(super) struct Interpolated(Vec<Pass>);

impl Interpolated {
    pub(super) fn new(
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        cuts: &[Cut],
        zero: &ChartPoint,
    ) -> Result<Self, PlanError> {
        // Use a proven enclosure, never the sampled mouth height, to
        // dismiss whole levels. Avoid meshing or scanning the stock for
        // this optimization. The local sweep test handles recessed floors.
        let stock_top = if cuts.iter().any(|cut| {
            matches!(
                cut.mode, CutMode::Interpolate { orbits, pitch }
                    if orbits.rings > 1. && cut.r_level - pitch > cut.tip_level
            )
        }) {
            env.stock.and_then(|stock| {
                stock
                    .enclosing_blank()
                    .or_else(|| stock.material_bounds().map(StockBlank::Box))
                    .map(|blank| blank.support_from(zero.point, zero.normal))
            })
        } else {
            None
        };
        let mut passes = Vec::new();
        let mut segment_count = 0;
        for cut in cuts {
            match cut.mode {
                CutMode::Cycle(_) => (),
                CutMode::Interpolate { orbits, pitch } => {
                    let path = pocket(job, env, cut, orbits, pitch, stock_top, &mut segment_count)?;
                    push_pass(&mut passes, cut.tip_level, path);
                }
                CutMode::ThreadMill { .. } => {
                    thread::passes(job, env, cut, &mut segment_count, &mut passes)?;
                }
            }
        }
        Ok(Self(passes))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Pattern for Interpolated {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        Ok(self.0.clone())
    }
}

fn push_pass(passes: &mut Vec<Pass>, depth: f64, path: ChartPath) {
    // Generation is bounded by MAX_SEGMENTS and every pass uses a segment.
    passes.push(Pass::Chart {
        info: PassInfo::cut(passes.len() as u32, depth),
        path,
        projection: None,
    });
}

fn pocket(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    cut: &Cut,
    orbits: BoreOrbits,
    pitch: f64,
    stock_top: Option<f64>,
    segment_count: &mut usize,
) -> Result<ChartPath, PlanError> {
    let layers = ((cut.r_level - cut.tip_level) / pitch).ceil();
    let rings = orbits.rings;
    let single_orbit = rings == 1.0;
    let finish = orbits.rough < orbits.finish;
    let rough_segments = if single_orbit {
        layers + 3.0
    } else {
        1.0 + layers * (2.0 * rings + 1.0)
    };
    let segments = rough_segments + if finish { 3.0 } else { 0.0 };
    if !segments.is_finite() || segments > (MAX_SEGMENTS - *segment_count) as f64 {
        return Err(invalid(
            job,
            Some(cut.mouth),
            "The bore needs too many helical turns or radial steps.",
        ));
    }
    *segment_count += segments as usize;
    let rings = rings as usize;
    let layers = layers as usize;
    let seed = orbits.seed_radius();
    let center = cut.center;
    let from = center + Vec2::X * seed;
    let mut paths = Chain::new(cut.r_level);
    // Only entire nonterminal pitches above the stock qualify. A flat
    // end exactly on its support removes no volume. Do not round a thin
    // positive layer into the empty interval.
    let air_levels = match stock_top {
        Some(top) if !single_orbit => (1..layers)
            .take_while(|&i| cut.r_level - i as f64 * pitch >= top)
            .count(),
        _ => 0,
    };
    let join = cut.r_level - air_levels as f64 * pitch;
    // A half turn at half radius has the length in XY of a quarter
    // turn on the cutting helix. Dropping a quarter pitch therefore
    // matches the tangent in 3D, at the original seam and depth.
    let approach = join + 0.25 * pitch;
    let margin = env.tolerance.total();
    let (first, mut level) = if air_levels > 0
        && seed / 2.0 > margin
        && approach > join + margin
        && approach < cut.r_level
        && job.feeds.plunge.is_finite()
        && job.feeds.plunge > 0.0
    {
        paths.line(center, center, approach, MoveKind::Plunge);
        paths.arc(center.midpoint(from), center, from, join, MoveKind::Ramp);
        (air_levels + 1, join)
    } else {
        paths.line(center, from, cut.r_level, MoveKind::Cut);
        (1, cut.r_level)
    };
    for layer in first..=layers {
        env.cancellation.check(&job.op, Stage::Pattern)?;
        let terminal = layer == layers;
        let next = if terminal {
            cut.tip_level
        } else {
            cut.r_level - layer as f64 * pitch
        };
        if next >= level {
            return Err(invalid(
                job,
                Some(cut.mouth),
                "The bore pitch cannot be represented at this depth.",
            ));
        }
        let fraction = (level - next) / pitch;
        let azimuth = if !terminal || (1.0 - fraction).abs() <= 1e-10 {
            Vec2::X
        } else {
            let (sin, cos) = sin_cos(TAU * fraction);
            Vec2::new(cos, sin)
        };
        let mut at = center + azimuth * seed;
        paths.arc(center, from, at, next, MoveKind::Ramp);
        level = next;
        // With one orbit the cutter reaches the centre on the terminal lap.
        if !terminal && (single_orbit || layer <= air_levels) {
            continue;
        }
        let cleared = if terminal {
            0 // Keep the complete floor at the requested depth.
        } else {
            cleared_rings(job, env, center, next, orbits)
        };
        if cleared == rings {
            continue;
        }
        for ring in cleared + 1..=rings {
            if ring > 1 {
                let radius = if ring == rings {
                    orbits.rough
                } else {
                    ring as f64 * seed
                };
                let out = center + azimuth * radius;
                paths.line(at, out, next, MoveKind::Cut);
                at = out;
            }
            paths.arc(center, at, at, next, MoveKind::Cut);
        }
        // The inner lap swept the floor along the entry radius, or its
        // envelope was already clear. Return to the shared seam for the
        // next full turn.
        // The last layer still returns to center for the finish leads.
        paths.line(
            at,
            if terminal { center } else { from },
            next,
            MoveKind::Cut,
        );
    }
    if finish {
        let edge = center + Vec2::X * orbits.finish;
        let lead_center = center.midpoint(edge);
        paths.arc(lead_center, center, edge, level, MoveKind::Cut);
        paths.arc(center, edge, edge, level, MoveKind::Cut);
        paths.arc(lead_center, edge, center, level, MoveKind::Cut);
    }
    Ok(paths.finish())
}

/// The complete cutter envelope through each ring contains every earlier
/// ring and radial transfer. A single clearance proof therefore covers the
/// entire prefix, even if a previous operation left a recessed floor.
fn cleared_rings(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    center: Point2,
    level: f64,
    orbits: BoreOrbits,
) -> usize {
    let Some(stock) = env.stock else { return 0 };
    let Ok(floor) = job.chart.lift(center, level) else {
        return 0;
    };
    let normal = floor.normal.get();
    let margin = env.tolerance.total();
    let cutter = env.assembly.cutter();
    let start = floor.point - normal * margin;
    let end = floor.point + normal * (cutter.flute_length() + margin);
    let centerline = Aabb3 {
        min: start.min(end),
        max: start.max(end),
    };
    // A cheap local check avoids the cylinder query for solid cores.
    if !stock.proves_clear(&Region::Box(centerline.expanded(margin)), margin) {
        return 0;
    }
    let radial_extent = Vec3::new(
        hypot(normal.y, normal.z),
        hypot(normal.z, normal.x),
        hypot(normal.x, normal.y),
    );
    let clear = |orbit| {
        let radius = orbit + cutter.profile().max_radius() + margin;
        let extent = radial_extent * radius;
        stock.proves_clear(
            &Region::Box(Aabb3 {
                min: centerline.min - extent,
                max: centerline.max + extent,
            }),
            margin,
        ) || stock.proves_clear(&Region::Cylinder { start, end, radius }, margin)
    };
    let rings = orbits.rings as usize;
    if clear(orbits.rough) {
        return rings;
    }
    // Probe nested envelopes logarithmically. A failed proof keeps that
    // ring and all larger ones, even when the stock answer is inconclusive.
    let (mut empty, mut keep) = (0, rings);
    while keep - empty > 1 {
        let mid = (empty + keep) / 2;
        if clear(mid as f64 * orbits.seed_radius()) {
            empty = mid;
        } else {
            keep = mid;
        }
    }
    empty
}

struct Chain {
    segments: Vec<Seg2>,
    depths: Vec<f64>,
    intents: Vec<SegmentIntent>,
}

impl Chain {
    fn new(level: f64) -> Self {
        Self {
            segments: Vec::new(),
            depths: vec![level],
            intents: Vec::new(),
        }
    }

    fn finish(self) -> ChartPath {
        ChartPath {
            segments: self.segments,
            depths: Some(self.depths),
            intent: Some(self.intents),
        }
    }

    fn push(&mut self, segment: Seg2, depth: f64, kind: MoveKind) {
        self.segments.push(segment);
        self.depths.push(depth);
        self.intents.push(SegmentIntent {
            kind: Some(kind),
            feed: None,
        });
    }

    fn line(&mut self, from: Point2, to: Point2, depth: f64, kind: MoveKind) {
        self.push(Seg2::Line { from, to }, depth, kind);
    }

    fn arc(&mut self, center: Point2, from: Point2, to: Point2, depth: f64, kind: MoveKind) {
        self.push(
            Seg2::Arc {
                from,
                to,
                center,
                ccw: true,
            },
            depth,
            kind,
        );
    }
}
