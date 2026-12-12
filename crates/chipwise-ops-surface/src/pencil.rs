//! Trace fixed-axis ball bitangencies and reachable fillets in residual material.

use std::{collections::BTreeSet, sync::Mutex};

use chipwise_camcore::{
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{PlanError, Projection, Stage},
    select::Selection,
};
use chipwise_contact::{LocateContact, LocateGrid, Locator};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{
    Aabb3, Bvh, ClosestHit, Point2, Point3, Polyline3, SurfaceHint, Unit3, UnitIn,
};
use chipwise_toolpath::{Contact, Feed, MoveKind, MoveTag, PoseSample};

use crate::rest::{
    Residue, RestFrame, RestNote, RestNoteKind, RestSettings, RestSource, chosen_face,
    contact_error, invalid,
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
    same_source_face: bool,
}

#[derive(Clone, Copy)]
struct TraceBall<'a, 'mesh> {
    locator: &'a Locator<'mesh>,
    radius: f64,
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
        let cutter = TraceBall {
            locator: &locator,
            radius,
        };
        let probe_radius = match self.settings.source {
            RestSource::InProcess => 2.0 * radius,
            RestSource::Reference(reference) => reference.corner_radius_mm,
        };
        let probe_diameter = 2.0 * probe_radius;
        let probe_tool = Cutter::new(
            CutterShape::Ball {
                diameter: probe_diameter,
            },
            probe_diameter,
        )
        .map_err(|error| invalid(ctx, error.to_string()))?;
        // The probe locates the fillet; the actual cutter and allowance
        // determine the emitted contact and clearance.
        let probe_locator = Locator::new(self.part, &probe_tool, 0.0, ctx.tolerance)
            .map_err(|error| contact_error(ctx, None, error))?;
        let probe = TraceBall {
            locator: &probe_locator,
            radius: probe_radius,
        };
        let mut result = Vec::new();
        for component in &residue.components {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let start = result.len();
            let mut traces = self.trace(&residue, selection, component.bounds, cutter, None)?;
            // Adjacent facets on a curved STEP face can create short direct
            // runs even where the real cutter fits the intended blend. Use
            // a verified fillet guide when one covers those same runs.
            if traces.is_empty()
                || traces
                    .iter()
                    .any(|trace| trace.iter().all(|node| node.same_source_face))
            {
                let projected =
                    self.trace(&residue, selection, component.bounds, probe, Some(cutter))?;
                let guides: Vec<_> = projected
                    .iter()
                    .filter_map(|trace| {
                        let face = trace.first()?.face;
                        trace.iter().all(|node| node.face == face).then(|| {
                            let bounds = Aabb3::from_points(trace.iter().map(|node| node.tip));
                            (face, bounds.expanded(radius * 0.25))
                        })
                    })
                    .collect();
                traces.retain(|trace| {
                    !guides.iter().any(|(face, bounds)| {
                        trace.iter().all(|node| {
                            node.same_source_face
                                && node.face == *face
                                && bounds.contains_point(node.tip)
                        })
                    })
                });
                traces.extend(projected);
            }
            // A crease shorter than the ball's radius is a sampling fragment,
            // not a corner worth its own entry and retract.
            traces.retain(|trace| {
                trace
                    .windows(2)
                    .map(|pair| pair[0].tip.distance(pair[1].tip))
                    .sum::<f64>()
                    >= radius
            });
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
                                && reaches_floor(&residue, hit.tip, radius)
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
        selection: &Selection,
        bounds: Aabb3,
        ball: TraceBall<'_, '_>,
        project: Option<TraceBall<'_, '_>>,
    ) -> Result<Vec<Vec<Node>>, PlanError> {
        let TraceBall { locator, radius } = ball;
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
                            selection,
                            bounds,
                            ball,
                            project,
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
        selection: &Selection,
        bounds: Aabb3,
        ball: TraceBall<'_, '_>,
        project: Option<TraceBall<'_, '_>>,
        [mut a, mut b]: [(Point2, LocateContact); 2],
    ) -> Result<Option<Node>, PlanError> {
        let TraceBall { locator, radius } = ball;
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
        let effective = if project.is_some() {
            radius
        } else {
            radius + self.settings.allowance_mm
        };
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
            if let Some(cutter) = project {
                if let Some(node) = self.project_fillet(
                    residue,
                    selection,
                    bounds,
                    cutter,
                    centre,
                    [first, second],
                )? {
                    return Ok(Some(node));
                }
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
            if !reaches_floor(residue, low.1.tip, radius)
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
                same_source_face: first.face == second.face,
            }));
        }
        Ok(None)
    }

    fn project_fillet(
        &self,
        residue: &Residue<'_>,
        selection: &Selection,
        bounds: Aabb3,
        cutter: TraceBall<'_, '_>,
        centre: Point3,
        support: [ClosestHit; 2],
    ) -> Result<Option<Node>, PlanError> {
        let [first, second] = support;
        let Some(inward) = Unit3::new(first.point.midpoint(second.point) - centre) else {
            return Ok(None);
        };
        // The ray between the oversized ball's witnesses intersects the
        // blend near its bisector. Require an intermediate surface normal so
        // the probe also crossing an already traced sharp edge adds no pass.
        let max_distance = 2.0 * first.distance.max(second.distance);
        let Some(fillet) = self.part.ray_cast(centre, inward, max_distance) else {
            return Ok(None);
        };
        if fillet.normal.get().dot(inward.get()) > -0.9
            || support
                .iter()
                .any(|side| fillet.normal.angle_to(&side.normal) < 0.06)
            || !chosen_face(selection, fillet.face)
        {
            return Ok(None);
        }
        let frame = residue.frame;
        let expected_tip = fillet.point
            - inward.get() * (cutter.radius + self.settings.allowance_mm)
            - frame.axis.get() * cutter.radius;
        let q = frame.local(expected_tip).truncate();
        if residue
            .ctx
            .region
            .is_some_and(|region| region.signed_clearance(q) < 0.0)
        {
            return Ok(None);
        }
        let located = residue.contact(cutter.locator, q)?;
        let (Some(triangle), Some(normal)) = (located.triangle, located.cc_normal) else {
            return Ok(None);
        };
        let tolerance = residue.ctx.tolerance.total();
        let excess_probe = located.cc_point
            + normal.get() * (self.settings.allowance_mm + self.settings.tolerance_mm);
        if self.part.mesh().face_of()[triangle as usize] != fillet.face
            || located.tip.distance(expected_tip) > tolerance
            || located.cc_point.distance(fillet.point) > (cutter.radius * 0.1).max(tolerance)
            || !reaches_floor(residue, located.tip, cutter.radius)
            || residue.ctx.stock.is_some() && !bounds.contains_point(frame.local(excess_probe))
            || !residue.excess_at(located.cc_point, normal)?
        {
            return Ok(None);
        }
        Ok(Some(Node {
            q,
            tip: located.tip,
            face: fillet.face.0,
            witness: Contact {
                point: located.cc_point,
                normal,
            },
            same_source_face: false,
        }))
    }
}

/// Whether a located tip lies on or above the cutting floor. The reach
/// covers the axial travel from the lower guide height and the ball centre
/// above the tip, both of which enter the contact solve.
fn reaches_floor(residue: &Residue<'_>, tip: Point3, radius: f64) -> bool {
    let reach = residue.heights[0].abs().max(residue.heights[1].abs()) + radius;
    at_or_above(residue.frame, residue.ctx.depth, tip, reach)
}

/// A tip resting on the floor matches it in exact arithmetic, but lifting
/// the guide, adding the axial travel and mapping back to the chart each
/// round. Allow only that roundoff, scaled by the coordinates involved;
/// any lower or nonfinite tip is rejected.
fn at_or_above(frame: RestFrame, depth: f64, tip: Point3, reach: f64) -> bool {
    let local = frame.local(tip);
    let scale = tip.abs().max_element() + local.abs().max_element() + depth.abs() + reach;
    let roundoff = 64.0 * f64::EPSILON * scale;
    tip.is_finite() && local.is_finite() && roundoff.is_finite() && local.z >= depth - roundoff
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

#[cfg(test)]
mod tests {
    use chipwise_geom::{Chart, Part, Rigid, glam::DQuat};

    use super::*;

    fn frame(rotation: DQuat, translation: Point3) -> RestFrame {
        let chart_to_part =
            Rigid::<Chart, Part>::from_rotation_translation(rotation, translation).unwrap();
        RestFrame {
            chart_to_part,
            axis: chart_to_part.apply_unit(UnitIn::new(Unit3::Z)).into_inner(),
        }
    }

    #[test]
    fn tips_located_on_a_rotated_floor_reach_it_and_lower_tips_do_not() {
        for (frame, depth) in [
            (
                frame(
                    DQuat::from_rotation_z(0.7) * DQuat::from_rotation_x(0.45),
                    Point3::new(-41.7, 18.3, 7.9),
                ),
                -3.7,
            ),
            (
                frame(
                    DQuat::from_rotation_y(-1.1) * DQuat::from_rotation_z(2.3),
                    Point3::new(250.0, -125.5, 63.25),
                ),
                12.25,
            ),
        ] {
            let heights: [f64; 2] = [depth - 10.0, depth + 20.0];
            let reach = heights[0].abs().max(heights[1].abs()) + 0.7;
            let axis = frame.axis.get();
            let mut rounded_low = 0;
            for i in 0..400 {
                let q = Point2::new(
                    f64::from(i % 20) * 0.37 - 3.1,
                    f64::from(i / 20) * 0.29 - 2.9,
                );
                // The locator's tip: guide at the lower height plus axial
                // travel that is exactly the floor in exact arithmetic.
                let tip = frame.point(q, heights[0]) + axis * (depth - heights[0]);
                rounded_low += usize::from(frame.local(tip).z < depth);
                assert!(at_or_above(frame, depth, tip, reach), "{q:?} {tip:?}");
                assert!(!at_or_above(frame, depth, tip - axis * 1e-9, reach));
                assert!(at_or_above(frame, depth, tip + axis * 1e-9, reach));
            }
            // The exact comparison would have dropped these floor tips.
            assert!(rounded_low > 0);
        }
    }

    #[test]
    fn nonfinite_tips_and_floors_never_reach() {
        let frame = frame(DQuat::from_rotation_x(0.3), Point3::new(1.0, 2.0, 3.0));
        for tip in [
            Point3::new(f64::NAN, 0.0, 0.0),
            Point3::new(0.0, f64::INFINITY, 0.0),
            Point3::new(0.0, 0.0, f64::INFINITY),
        ] {
            assert!(!at_or_above(frame, 0.0, tip, 1.0), "{tip:?}");
        }
        let tip = frame.point(Point2::ZERO, 1.0);
        for depth in [f64::NAN, f64::NEG_INFINITY] {
            assert!(!at_or_above(frame, depth, tip, 1.0), "{depth}");
        }
        assert!(!at_or_above(frame, 0.0, tip, f64::INFINITY));
    }
}
