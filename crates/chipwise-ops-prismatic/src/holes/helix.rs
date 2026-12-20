//! Chart passes for helical boring and internal thread milling.

use std::f64::consts::TAU;

use chipwise_camcore::{
    pattern::{ChartPath, Pass, PassInfo, Pattern, PatternCtx, SegmentIntent},
    pipeline::{OpInput, PlanEnv, PlanError, Stage},
};
use chipwise_geom::{Aabb3, Point2, Vec2, Vec3, plane2d::Seg2};
use chipwise_stockview::Region;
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
    ) -> Result<Self, PlanError> {
        let mut passes = Vec::new();
        let mut segment_count = 0;
        for cut in cuts {
            match cut.mode {
                CutMode::Cycle(_) => (),
                CutMode::Interpolate { orbits, pitch } => {
                    let path = pocket(job, env, cut, orbits, pitch, &mut segment_count)?;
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
    let mut level = cut.r_level;
    let mut paths = Chain::new(level);
    paths.line(center, from, level, MoveKind::Cut);
    for layer in 1..=layers {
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
        // When the cutter covers the centre on the final orbit, continue
        // the helix and finish once at depth. Cutter reach is checked against
        // the full material depth. Wider bores still clear successive rings
        // at each level to leave no unmachined core.
        if single_orbit && !terminal {
            continue;
        }
        // Skipping a circle with the same start and end introduces no new
        // motion. Require its entire cutting envelope to be empty in the
        // incoming snapshot so it cannot increase engagement on later cuts.
        let lap_in_air = !terminal && inner_lap_is_clear(job, env, center, next, seed);
        if !lap_in_air {
            paths.arc(center, at, at, next, MoveKind::Cut);
        }
        for ring in 2..=rings {
            let radius = if ring == rings {
                orbits.rough
            } else {
                ring as f64 * seed
            };
            let out = center + azimuth * radius;
            paths.line(at, out, next, MoveKind::Cut);
            paths.arc(center, out, out, next, MoveKind::Cut);
            at = out;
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

fn inner_lap_is_clear(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    center: Point2,
    level: f64,
    orbit: f64,
) -> bool {
    let Some(stock) = env.stock else { return false };
    let Ok(floor) = job.chart.lift(center, level) else {
        return false;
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
        return false;
    }
    let radius = orbit + cutter.profile().max_radius() + margin;
    let extent = radius
        * Vec3::new(
            hypot(normal.y, normal.z),
            hypot(normal.z, normal.x),
            hypot(normal.x, normal.y),
        );
    stock.proves_clear(
        &Region::Box(Aabb3 {
            min: centerline.min - extent,
            max: centerline.max + extent,
        }),
        margin,
    ) || stock.proves_clear(&Region::Cylinder { start, end, radius }, margin)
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
