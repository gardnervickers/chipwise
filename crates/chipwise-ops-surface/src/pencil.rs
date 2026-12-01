//! Trace fixed-axis ball bitangencies in the residual material.

use std::{collections::BTreeSet, sync::Mutex};

use chipwise_camcore::{
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, Projection, Stage},
    select::Selection,
};
use chipwise_contact::{LocateContact, LocateGrid, Locator};
use chipwise_cutter::CutterShape;
use chipwise_geom::{Aabb3, Bvh, Point2, Point3, Polyline3, SurfaceHint, Unit3, UnitIn};
use chipwise_toolpath::{Contact, Feed, MoveKind, MoveTag, PoseSample};

use crate::rest::{
    Residue, RestNote, RestNoteKind, RestSettings, RestSource, chosen_face, contact_error, invalid,
};

/// Fixed-axis pencil finishing with a ball-end cutter.
pub struct Pencil<'a> {
    /// Full protected part.
    pub part: &'a Bvh<'a>,
    /// Residue and allowance settings.
    pub settings: RestSettings,
    /// Number of additional passes on each side.
    pub offset_passes: u32,
    /// Gap between offset passes in chart millimetres.
    pub stepover_mm: f64,
    /// Feed for the exact bitangent poses in mm/min.
    pub cut_feed: f64,
    /// Typed residue notes from this plan attempt.
    pub notes: &'a Mutex<Vec<RestNote>>,
}

#[derive(Clone, Copy)]
struct Node {
    q: Point2,
    tip: Point3,
    witness: Contact,
    face: u32,
}

impl Pattern for Pencil<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_selected(ctx, &Selection::default(), ctx.region)
    }

    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        _: &[chipwise_geom::plane2d::Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        Err(crate::rest::require_containment_area(ctx))
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        _region: Option<&chipwise_geom::plane2d::Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        let CutterShape::Ball { diameter } = *ctx.cutter.shape() else {
            return Err(invalid(ctx, "Pencil finishing requires a ball-end cutter."));
        };
        if !self.stepover_mm.is_finite()
            || self.stepover_mm <= 0.0
            || !self.cut_feed.is_finite()
            || self.cut_feed <= 0.0
            || self.offset_passes > 64
        {
            return Err(invalid(
                ctx,
                "Pencil finishing needs positive spacing and feed and at most 64 offsets per side.",
            ));
        }
        if let RestSource::Reference(reference) = self.settings.source
            && reference.corner_radius_mm <= diameter * 0.5
        {
            return Err(invalid(
                ctx,
                "The reference corner radius must be larger than the pencil ball radius.",
            ));
        }
        let mut residue = Residue::new(ctx, self.part, self.settings, selection)?;
        let radius = diameter * 0.5;
        let locator = Locator::new(
            self.part,
            ctx.cutter,
            self.settings.allowance_mm,
            ctx.tolerance,
        )
        .map_err(|error| contact_error(ctx, None, error))?;
        let mut result = Vec::new();
        for component in &residue.components {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let start = result.len();
            let traces = self.trace(&residue, &locator, selection, component.bounds, radius)?;
            for trace in traces {
                let depth = trace
                    .iter()
                    .map(|sample| residue.frame.local(sample.tip).z)
                    .fold(f64::NEG_INFINITY, f64::max);
                result.push(Pass::Poses {
                    info: PassInfo::cut(result.len() as u32, depth),
                    samples: trace
                        .iter()
                        .map(|node| PoseSample {
                            tip: node.tip,
                            axis: residue.frame.axis,
                            kind: MoveKind::Cut,
                            feed: Feed::PerMinute(self.cut_feed),
                            contact: Some(node.witness),
                            tag: MoveTag {
                                source: vec![node.face],
                                ..Default::default()
                            },
                        })
                        .collect(),
                });
                for offset in 1..=self.offset_passes {
                    for sign in [-1.0, 1.0] {
                        let run =
                            signed_offset(&trace, sign * f64::from(offset) * self.stepover_mm);
                        let mut guide = Vec::new();
                        let flush = |guide: &mut Vec<Point3>,
                                     result: &mut Vec<Pass>|
                         -> Result<(), PlanError> {
                            if guide.len() > 1 {
                                let path = Polyline3::new(std::mem::take(guide))
                                    .map_err(|error| invalid(ctx, error.to_string()))?;
                                if path.points().len() > 1 {
                                    result.push(Pass::Guide {
                                        info: PassInfo::cut(result.len() as u32, depth),
                                        path,
                                        projection: Some(Projection::ToolAxis),
                                    });
                                }
                            }
                            guide.clear();
                            Ok(())
                        };
                        for point in run {
                            if ctx
                                .region
                                .is_some_and(|region| region.signed_clearance(point) < 0.0)
                            {
                                flush(&mut guide, &mut result)?;
                                continue;
                            }
                            let hit = residue.contact(&locator, point)?;
                            let selected = hit.triangle.is_some_and(|i| {
                                chosen_face(selection, self.part.mesh().face_of()[i as usize])
                            });
                            if let Some(normal) = hit.cc_normal
                                && hit.touched
                                && selected
                                && residue.frame.local(hit.tip).z >= ctx.depth
                                && component
                                    .bounds
                                    .expanded(radius)
                                    .contains_point(residue.frame.local(hit.cc_point))
                                && residue.excess_at(hit.cc_point, normal)?
                            {
                                guide.push(residue.frame.point(point, ctx.depth));
                            } else {
                                flush(&mut guide, &mut result)?;
                            }
                        }
                        flush(&mut guide, &mut result)?;
                    }
                }
            }
            if result.len() == start && component.volume > 0.0 {
                residue.notes.push(RestNote {
                    kind: RestNoteKind::Unreachable,
                    location: component.location,
                    volume_mm3: component.volume,
                    max_thickness_mm: component.thickness,
                });
            }
        }
        *self
            .notes
            .lock()
            .map_err(|error| invalid(ctx, error.to_string()))? = residue.notes;
        Ok(result)
    }
}

impl Pencil<'_> {
    fn trace(
        &self,
        residue: &Residue<'_>,
        locator: &Locator<'_>,
        selection: &Selection,
        bounds: Aabb3,
        radius: f64,
    ) -> Result<Vec<Vec<Node>>, PlanError> {
        let ctx = residue.ctx;
        let pitch = (radius * 0.25)
            .min(self.stepover_mm)
            .max(self.settings.tolerance_mm);
        let lower = bounds.min.truncate() - Point2::splat(radius + pitch * 0.5);
        let upper = bounds.max.truncate() + Point2::splat(radius);
        let dimensions = ((upper - lower) / pitch).ceil();
        let [nx, ny] = (dimensions + Point2::ONE).to_array().map(|v| v as usize);
        if nx.checked_mul(ny).is_none_or(|n| n > 300_000) {
            return Err(invalid(
                ctx,
                "Pencil contact grid exceeds its sample budget.",
            ));
        }
        let frame = residue.frame;
        let origin = frame.point(lower, residue.heights[0]);
        let grid = locator
            .locate_grid(&LocateGrid {
                origin,
                axis: frame.axis,
                x_dir: frame
                    .chart_to_part
                    .apply_unit(UnitIn::new(Unit3::X))
                    .into_inner(),
                nx,
                ny,
                step: pitch,
                t_min: 0.0,
                t_max: residue.heights[1] - residue.heights[0],
            })
            .map_err(|error| contact_error(ctx, Some(origin), error))?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| contact_error(ctx, Some(origin), error))?;
        let mut nodes = Vec::new();
        let mut horizontal = vec![None; grid.len()];
        let mut vertical = vec![None; grid.len()];
        for y in 0..ny {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            for x in 0..nx {
                let i = y * nx + x;
                let q = lower + pitch * Point2::new(x as f64, y as f64);
                for (permitted, j, delta, edges) in [
                    (x + 1 < nx, i + 1, Point2::X, &mut horizontal),
                    (y + 1 < ny, i + nx, Point2::Y, &mut vertical),
                ] {
                    if permitted
                        && let Some(node) = self.crossing(
                            residue,
                            locator,
                            selection,
                            bounds,
                            radius,
                            [(q, grid[i]), (q + delta * pitch, grid[j])],
                        )?
                    {
                        edges[i] = Some(nodes.len());
                        nodes.push(node);
                    }
                }
            }
        }
        let mut adjacent = vec![BTreeSet::new(); nodes.len()];
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let i = y * nx + x;
                let edge = [
                    horizontal[i],
                    vertical[i + 1],
                    horizontal[i + nx],
                    vertical[i],
                ];
                let crossings: Vec<_> = edge.into_iter().flatten().collect();
                match crossings.as_slice() {
                    [a, b] => connect(&mut adjacent, *a, *b),
                    [a, b, c, d] => {
                        let gap = |i: usize, j: usize| nodes[i].tip.distance(nodes[j].tip);
                        if gap(*a, *b) + gap(*c, *d) <= gap(*a, *d) + gap(*b, *c) {
                            connect(&mut adjacent, *a, *b);
                            connect(&mut adjacent, *c, *d);
                        } else {
                            connect(&mut adjacent, *a, *d);
                            connect(&mut adjacent, *b, *c);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut traces = Vec::new();
        let starts: Vec<_> = (0..nodes.len())
            .filter(|&i| adjacent[i].len() == 1)
            .chain(0..nodes.len())
            .collect();
        for start in starts {
            let mut run = vec![nodes[start]];
            let mut i = start;
            while let Some(j) = adjacent[i].pop_first() {
                adjacent[j].remove(&i);
                if run
                    .last()
                    .is_none_or(|last| last.tip.distance(nodes[j].tip) > 1e-8)
                {
                    run.push(nodes[j]);
                }
                i = j;
                if i == start {
                    break;
                }
            }
            if run.len() > 1 {
                traces.push(run);
            }
        }
        Ok(traces)
    }

    fn crossing(
        &self,
        residue: &Residue<'_>,
        locator: &Locator<'_>,
        selection: &Selection,
        bounds: Aabb3,
        radius: f64,
        [mut a, mut b]: [(Point2, LocateContact); 2],
    ) -> Result<Option<Node>, PlanError> {
        let tolerance = residue
            .ctx
            .tolerance
            .share(chipwise_geom::tolerance::ToleranceStage::Contact);
        let distinct = |a: LocateContact, b: LocateContact| {
            a.touched
                && b.touched
                && a.cc_point.distance(b.cc_point) > (radius * 0.15).max(tolerance * 4.0)
        };
        if !distinct(a.1, b.1)
            || a.1
                .cc_normal
                .zip(b.1.cc_normal)
                .is_none_or(|(a, b)| a.angle_to(&b) < 0.12)
        {
            return Ok(None);
        }
        let axis = residue.frame.axis.get();
        for _ in 0..36 {
            if a.0.distance(b.0) <= tolerance.min(1e-4) * 0.25 {
                break;
            }
            let q = a.0.midpoint(b.0);
            let contact = residue.contact(locator, q)?;
            if !contact.touched {
                return Ok(None);
            }
            if contact.cc_point.distance(a.1.cc_point) < contact.cc_point.distance(b.1.cc_point) {
                a = (q, contact);
            } else {
                b = (q, contact);
            }
        }
        let (low, other) = if a.1.t <= b.1.t { (a, b) } else { (b, a) };
        let centre = low.1.tip + axis * radius;
        // The losing triangle can change between the two sides. In particular,
        // a vertical wall may beat the floor at its upper edge in the axial
        // solve. Query all triangles near the lower ball's centre in that case.
        let effective = radius + self.settings.allowance_mm;
        let band = tolerance.min(radius * 0.025);
        let mut candidates = Vec::new();
        if let Some(triangle) = other.1.triangle {
            candidates.push(triangle);
        }
        if (a.1.t - b.1.t).abs() > band {
            self.part
                .triangles_in_aabb(
                    &Aabb3 {
                        min: centre - Point3::splat(effective + band),
                        max: centre + Point3::splat(effective + band),
                    },
                    &mut candidates,
                )
                .map_err(|error| invalid(residue.ctx, error.to_string()))?;
        }
        let Some(first) = low
            .1
            .triangle
            .and_then(|i| self.part.closest_point_on_triangle(centre, i))
        else {
            return Ok(None);
        };
        if (first.distance - effective).abs() > band {
            return Ok(None);
        }
        for second in candidates
            .into_iter()
            .filter_map(|i| self.part.closest_point_on_triangle(centre, i))
        {
            if (second.distance - effective).abs() > band
                || first.point.distance(second.point) <= (radius * 0.15).max(band * 4.0)
                || first.normal.angle_to(&second.normal) < 0.12
                || !(centre - first.point)
                    .dot(first.normal.get())
                    .is_sign_positive()
                || !(centre - second.point)
                    .dot(second.normal.get())
                    .is_sign_positive()
            {
                continue;
            }
            let chosen = [first, second]
                .into_iter()
                .find(|hit| chosen_face(selection, hit.face));
            let Some(chosen) = chosen else { continue };
            if self.settings.source == RestSource::InProcess
                && !bounds
                    .expanded(radius)
                    .contains_point(residue.frame.local(chosen.point))
            {
                continue;
            }
            if let RestSource::Reference(tool) = self.settings.source
                && [first, second].into_iter().any(|hit| {
                    self.part
                        .mesh()
                        .faces()
                        .iter()
                        .find(|face| face.id == hit.face)
                        .is_some_and(|face| match face.hint {
                            SurfaceHint::Cylinder { radius_mm, .. }
                            | SurfaceHint::Sphere { radius_mm, .. } => {
                                radius_mm >= tool.corner_radius_mm
                            }
                            SurfaceHint::Torus { minor_mm, .. } => {
                                minor_mm >= tool.corner_radius_mm
                            }
                            _ => false,
                        })
                })
            {
                continue;
            }
            let midpoint = first.point.midpoint(second.point);
            let preferred =
                (residue.frame.local(centre) - residue.frame.local(midpoint)).truncate();
            if residue.frame.local(low.1.tip).z < residue.ctx.depth
                || residue
                    .ctx
                    .region
                    .is_some_and(|region| region.signed_clearance(low.0) < 0.0)
            {
                continue;
            }
            // Sample the wedge between the two contacts inside the current
            // ball. The contacts themselves can already be clean.
            let Some(normal) = Unit3::new(centre - midpoint) else {
                continue;
            };
            let near_ball =
                centre - normal.get() * (radius - self.settings.tolerance_mm * 0.5).max(0.0);
            if !(residue.in_stock(near_ball)? && residue.in_reference(near_ball, preferred)?)
                && !residue.excess_at(chosen.point, chosen.normal)?
            {
                continue;
            }
            return Ok(Some(Node {
                q: low.0,
                tip: low.1.tip,
                face: chosen.face.0,
                witness: Contact {
                    point: chosen.point,
                    normal: chosen.normal,
                },
            }));
        }
        Ok(None)
    }
}

fn connect(adjacent: &mut [BTreeSet<usize>], a: usize, b: usize) {
    adjacent[a].insert(b);
    adjacent[b].insert(a);
}

fn signed_offset(trace: &[Node], offset: f64) -> Vec<Point2> {
    trace
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let prior = trace[i.saturating_sub(1)].q;
            let next = trace[(i + 1).min(trace.len() - 1)].q;
            node.q + (next - prior).normalize_or_zero().perp() * offset
        })
        .collect()
}
