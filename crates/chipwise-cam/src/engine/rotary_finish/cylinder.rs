//! Radial ball contact on the intact portions of an outer STEP cylinder.
//! Uncertain intervals keep the ordinary projection onto the entire part.

use chipwise_camcore::{
    axis::{AxisCtx, AxisPolicy, AxisRequest, ChartNormal, ExplicitAxes, PassPoint},
    pattern::{Pass, Pattern, PatternCtx, SchedulingConstraints},
    pipeline::{FingerprintHasher, OpInput, PlanEnv, PlanError, Projection, Stage},
};
use chipwise_geom::{
    Aabb3, Point3,
    plane2d::Seg2,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_ops_rotary::{finish::HelicalFinish, wrapped::WrapFrame};
use chipwise_toolpath::{Contact, MoveKind, MoveTag, PoseSample};
use haecceity::{
    geom::{COORD_FLOOR, Curve, Surface},
    uv::FaceDomain,
};

const ROUND_OFF: f64 = 1e-8;

struct Support<'a> {
    id: u32,
    radius: f64,
    surface: &'a Surface,
    domain: &'a FaceDomain,
    trims: Vec<Aabb3>,
}

impl<'a> Support<'a> {
    fn new(part: &'a crate::Part, frame: &WrapFrame, id: u32) -> Option<Self> {
        let index = id as usize;
        let source = part.step_source()?.geometry().ok()?;
        let face = source.faces.get(index)?;
        let (base, axis, radius) = part
            .model
            .as_ref()?
            .source_cylinder(index, &part.analysis["faces"][index])?;
        // The chart uses the outermost measured vertex. A trim on a
        // spline intersection can differ from the placed cylinder within
        // file precision. Keep the chart coordinates and drive the exact
        // source radius, without extending that allowance to axis alignment.
        let precision = source
            .file_uncertainty()
            .unwrap_or(0.)
            .clamp(ROUND_OFF, COORD_FLOOR);
        if source.frame_points_outward(index) != Some(true)
            || !source.solid_is_valid(face.solid?)
            || (radius - frame.radius()).abs() > precision
            || frame.cylindrical(base).1 > ROUND_OFF
            || axis.get().cross(frame.axis().get()).length() > 1e-12
        {
            return None;
        }
        let mut trims = Vec::new();
        for wire in &face.loops {
            if wire.edges.is_empty() || wire.vertex.is_some() {
                return None;
            }
            for &(id, forward) in &wire.edges {
                if source.unresolved_edges().contains(&id) {
                    return None;
                }
                // A periodic seam is traversed twice in opposite directions.
                if wire.edges.contains(&(id, !forward)) {
                    continue;
                }
                let edge = source.edges.get(id)?;
                let mut bounds = Aabb3::from_points([edge.start, edge.end].map(Point3::from_array));
                // Enclose the entire trim, including between its mesh vertices.
                match &edge.curve {
                    Curve::Line { .. } => (),
                    Curve::Circle { frame, radius }
                    | Curve::Ellipse {
                        frame,
                        major: radius,
                        ..
                    } => {
                        let center = Point3::from_array(frame.origin);
                        let extent = (Point3::from_array(frame.x).abs()
                            + Point3::from_array(frame.y).abs())
                            * *radius;
                        bounds.include_point(center - extent);
                        bounds.include_point(center + extent);
                    }
                    Curve::Nurbs(curve) => {
                        // A rational spline stays in the control hull only
                        // with nonnegative basis functions and positive weights.
                        if !curve.weights().iter().all(|w| w.is_finite() && *w > 0.) {
                            return None;
                        }
                        for &p in curve.control_points() {
                            let pole = Point3::from_array(p);
                            if !pole.is_finite() {
                                return None;
                            }
                            bounds.include_point(pole);
                        }
                    }
                }
                trims.push(bounds);
            }
        }
        Some(Self {
            id,
            radius,
            surface: &face.surface,
            domain: source.domain(index)?,
            trims,
        })
    }

    // The source domain supplies membership at one station. The entire
    // continuous helix segment stays on that side of the boundary if its
    // box, expanded for chord deviation, misses every trim enclosure.
    fn contains(&self, p: Point3, sweep: &Aabb3) -> bool {
        !self.trims.iter().any(|b| b.intersects(sweep))
            && self
                .surface
                .parameters(p.to_array(), None)
                .is_some_and(|(u, v)| self.domain.contains(u, v))
    }
}

pub(super) struct Radial;
impl AxisPolicy for Radial {
    fn explicit_axes(&self) -> ExplicitAxes {
        ExplicitAxes::Solver
    }
    fn axis(&self, at: &PassPoint, ctx: &AxisCtx<'_>) -> AxisRequest {
        ChartNormal.axis(at, ctx)
    }
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/radial-ball");
    }
}

pub(super) struct OnCylinder<'a> {
    turns: &'a HelicalFinish,
    supports: Vec<Support<'a>>,
    key: crate::freeform::SourceKey,
}

impl<'a> OnCylinder<'a> {
    pub(super) fn new(
        turns: &'a HelicalFinish,
        part: &'a crate::Part,
        frame: &WrapFrame,
        selected: &[u32],
    ) -> Option<Self> {
        let supports: Vec<_> = selected
            .iter()
            .filter_map(|&id| Support::new(part, frame, id))
            .collect();
        let outer = supports.first()?.radius;
        if supports.iter().any(|s| s.radius != outer) {
            return None;
        }
        Some(Self {
            turns,
            supports,
            key: part.step_source()?.source_key(),
        })
    }
}

impl Pattern for OnCylinder<'_> {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-cylinder");
        self.turns.fingerprint(h);
        h.write_value(&self.key);
        for support in &self.supports {
            h.write_u64(u64::from(support.id));
        }
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.turns.generate(ctx)
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        _: Option<SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        // Only a zero-allowance radial ball has its tip on the surface.
        // The regular locator accounts for allowance on the whole cutter.
        (job.allowance == 0.).then(|| self.solve(ctx, job, env))
    }
}

impl OnCylinder<'_> {
    fn solve(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<Vec<Pass>, PlanError> {
        let original = self.turns.generate(ctx)?;
        let reference = self.turns.finish.envelope_radius;
        let radius = self.supports[0].radius;
        let surface = radius - reference;
        // Uniform decimal subdivisions keep equal pitch through the turn.
        // For a helix only the radial component has a nonzero second
        // derivative, so linear interpolation errs by at most R*dθ²/8.
        let limit = ctx
            .tolerance
            .share(ToleranceStage::Contact)
            .min(ToleranceBudget::finishing().share(ToleranceStage::Contact));
        let steps = std::f64::consts::TAU * (radius / (8.0 * limit)).sqrt();
        let Some(n) = (0..=5)
            .flat_map(|p| [1, 2, 5].map(|k| k * 10usize.pow(p)))
            .find(|&n| n >= 8 && n as f64 >= steps)
        else {
            return Ok(original);
        };
        let bound = radius * (std::f64::consts::TAU / n as f64).powi(2) / 8.0 + ROUND_OFF;
        if original.len().saturating_mul(n) > 1_000_000 {
            return Ok(original);
        }
        let mut points = Vec::new();
        let mut cells = Vec::new();
        let mut passes = Vec::new();
        for pass in &original {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let Pass::Chart { path, .. } = pass else {
                return Ok(original);
            };
            let [Seg2::Line { from, to }] = path.segments[..] else {
                return Ok(original);
            };
            let kind = path
                .intent
                .as_ref()
                .and_then(|i| i.first())
                .and_then(|i| i.kind);
            if kind == Some(MoveKind::Ramp) && points.is_empty() {
                passes.push(pass.clone());
                continue;
            }
            if kind != Some(MoveKind::Cut)
                || ((to.y - from.y) / reference - std::f64::consts::TAU).abs() > 1e-8
            {
                return Ok(original);
            }
            for i in 0..=n {
                if i == 0 && !points.is_empty() {
                    continue;
                }
                let q = if i == n {
                    to
                } else {
                    from.lerp(to, i as f64 / n as f64)
                };
                let Ok(p) = ctx.chart.lift(q, surface) else {
                    return Ok(original);
                };
                points.push((q, p));
            }
        }
        for (i, pair) in points.windows(2).enumerate() {
            if i % n == 0 {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            }
            let [a, b] = [pair[0].1.point, pair[1].1.point];
            let sweep = Aabb3::from_points([a, b]).expanded(bound + COORD_FLOOR);
            cells.push(
                self.supports
                    .iter()
                    .find(|s| s.contains(a, &sweep))
                    .map(|s| s.id),
            );
        }
        // Leave the guide one full supported chord on either side of a trim.
        // At the join, locate the same station from the same floor as the
        // adjacent projected guide. Raising that floor to the round can
        // create a spurious touch-to-air transition and interrupt the cut.
        let mut solved = vec![None; cells.len()];
        for (i, triple) in cells.windows(3).enumerate() {
            if triple[0] == triple[1] && triple[1] == triple[2] {
                solved[i + 1] = triple[1];
            }
        }
        if !solved.iter().any(Option::is_some) {
            return Ok(original);
        }
        let ramp_count = passes.len();
        // A supported exit needs no handoff back to the mesh. When the
        // entire first ring is supported, run the same stock-aware ramp
        // against the source radius and keep its landing there.
        let last = cells.len() - 1;
        if solved[last - 1] == cells[last] {
            solved[last] = cells[last];
        }
        if cells[0].is_some() && cells[..n].iter().all(|&id| id == cells[0]) {
            solved[0] = cells[0];
        }
        let Ok(locator) =
            chipwise_contact::Locator::new(env.part_bvh, ctx.cutter, job.allowance, ctx.tolerance)
        else {
            return Ok(original);
        };
        let locator = locator.with_backend(env.scene.backend());
        let join = |i: usize, id: u32| {
            let floor = ctx.chart.lift(points[i].0, job.depth).ok()?;
            let query = chipwise_contact::LocateQuery::axial(
                floor.point,
                floor.normal,
                0.,
                -job.depth + job.clearance_margin,
            );
            let hit = locator.locate(&query).ok()?;
            // Displacing one or both endpoints moves a line at most as
            // far as its larger endpoint displacement.
            (env.part.face_of().get(hit.triangle? as usize)?.0 == id
                && bound + points[i].1.point.distance(hit.tip)
                    <= ctx.tolerance.share(ToleranceStage::Contact))
            .then_some(hit)
        };
        // If the mesh is too coarse here, extend its guide until the next
        // station fits. Never bridge an unsupported interval.
        let mut handoffs = std::collections::BTreeMap::new();
        for reverse in [false, true] {
            for k in 1..solved.len() {
                let (i, neighbor, station) = if reverse {
                    (last - k, last - k + 1, last - k + 1)
                } else {
                    (k, k - 1, k)
                };
                if solved[neighbor].is_none()
                    && let Some(id) = solved[i]
                {
                    ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                    if let Some(hit) = join(station, id) {
                        handoffs.insert(station, hit);
                    } else {
                        solved[i] = None;
                    }
                }
            }
        }
        if !solved.iter().any(Option::is_some) {
            return Ok(original);
        }
        if solved[0].is_some() {
            let mut entry = self.turns.clone();
            entry.surface = surface;
            let mut revised = entry.generate(ctx)?;
            let Some(count) = revised.len().checked_sub(cells.len() / n) else {
                return Ok(original);
            };
            revised.truncate(count);
            if !land_on_surface(&mut revised, surface) {
                return Ok(original);
            }
            passes = revised;
        }
        let mut start = 0;
        while start < cells.len() {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let turn = start / n;
            let mut info = original[ramp_count + turn].info();
            info.id = passes.len() as u32;
            let mut end = start + 1;
            while end < (turn + 1) * n && solved[end] == solved[start] {
                end += 1;
            }
            if let Some(id) = solved[start] {
                let mut samples: Vec<_> = points[start..=end]
                    .iter()
                    .map(|(_, p)| PoseSample {
                        tip: p.point,
                        axis: p.normal,
                        kind: MoveKind::Cut,
                        feed: job.feeds.for_kind(MoveKind::Cut),
                        contact: Some(Contact {
                            point: p.point,
                            normal: p.normal,
                        }),
                        tag: MoveTag {
                            source: vec![id],
                            ..Default::default()
                        },
                    })
                    .collect();
                for i in [start, end] {
                    if let Some(hit) = handoffs.get(&i) {
                        let sample = &mut samples[i - start];
                        sample.tip = hit.tip;
                        sample.contact = hit.cc_normal.map(|normal| Contact {
                            point: hit.cc_point,
                            normal,
                        });
                    }
                }
                passes.push(Pass::Poses { info, samples });
            } else {
                let Pass::Chart {
                    path, projection, ..
                } = &original[ramp_count + turn]
                else {
                    unreachable!()
                };
                let mut path = path.clone();
                path.segments[0] = Seg2::Line {
                    from: points[start].0,
                    to: points[end].0,
                };
                passes.push(Pass::Chart {
                    info,
                    path,
                    projection: projection.clone(),
                });
            }
            start = end;
        }
        Ok(passes)
    }
}

/// The stock-aware ramp over an intact first ring stays at or outside
/// the source radius. Resolve the chart and check every chord, without
/// creating a touch-to-air split against a facet at the landing.
fn land_on_surface(ramp: &mut [Pass], surface: f64) -> bool {
    let Some(Pass::Chart { path, .. }) = ramp.last_mut() else {
        return false;
    };
    let Some(end) = path.depths.as_mut().and_then(|d| d.last_mut()) else {
        return false;
    };
    *end = surface;
    for pass in ramp {
        let Pass::Chart {
            projection, path, ..
        } = pass
        else {
            return false;
        };
        if !path
            .depths
            .as_ref()
            .is_some_and(|d| d.iter().all(|&z| z >= surface))
            || !path
                .intent
                .as_ref()
                .is_some_and(|intent| intent.iter().all(|i| i.kind == Some(MoveKind::Ramp)))
        {
            return false;
        }
        *projection = Some(Projection::CheckOnly);
    }
    true
}
