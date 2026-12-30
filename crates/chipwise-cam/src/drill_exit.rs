//! Reconcile the drill with cuts on the other side after the last setup.
//! This is a check of nominal planned motion, never permission to travel
//! farther or a condition for posting. No cross-setup result is cached.

use crate::{
    Bounds, Job, OperationOutcome, PlanWarning, PlanWarningCode, SetupProgram, Stock,
    WarningTarget,
    engine::{environment, spec::params::BREAKTHROUGH},
    intent::{HoleKind, HoleStop, Target},
};
use chipwise_cutter::{Cutter, CutterShape};
use chipwise_geom::{Point2, Point3, PointIn};
use chipwise_ops_prismatic::holes::point_height;
use chipwise_toolpath::{MoveKind, Span, Toolpath};
use serde_json::Value;

const EPS: f64 = 1e-7;

struct Path<'a> {
    path: &'a Toolpath,
    offset: &'a str,
    cutter: Option<Cutter>,
}

fn accepted_paths<'a>(
    job: &Job,
    library: &Value,
    programs: &'a [SetupProgram],
    outcomes: &[OperationOutcome],
) -> Vec<Path<'a>> {
    let tools = environment::import_library(library).ok();
    programs
        .iter()
        .flat_map(|pg| pg.toolpaths.iter().map(move |path| (pg, path)))
        .filter_map(|(pg, path)| {
            let outcome = outcomes.iter().find(|o| o["id"] == path.op.0)?;
            if outcome["status"] != "planned" || outcome.holds_collision() {
                return None;
            }
            let cutter = tools.as_ref().and_then(|tools| {
                let op = job.operations.iter().find(|o| o.id == path.op.0)?;
                let tool = environment::tool_definition(tools, op, &path.tool.0).ok()?;
                Some(environment::assembly(tools, &tool).ok()?.cutter().clone())
            });
            Some(Path {
                path,
                offset: &pg.work_offset,
                cutter,
            })
        })
        .collect::<Vec<_>>()
}

pub(super) fn reconcile(
    warnings: &mut Vec<PlanWarning>,
    job: &Job,
    stock: Bounds,
    library: &Value,
    programs: &[SetupProgram],
    outcomes: &[OperationOutcome],
) {
    let paths = std::cell::OnceCell::new();
    // Preserve every planned stroke, including a second drill at the same
    // feature. Only the initial geometry note is eligible for replacement.
    let mut generic: std::collections::HashMap<_, _> = warnings
        .iter()
        .enumerate()
        .filter(|(_, w)| w.code == PlanWarningCode::ThroughHoleShort)
        .map(|(i, w)| (w.target.clone(), i))
        .collect();
    for outcome in outcomes {
        let Some(intent) = outcome.intent() else {
            continue;
        };
        let Target::Holes(holes) = &intent.target else {
            continue;
        };
        if holes.cuts.kind != HoleKind::Drilling || outcome.holds_collision() {
            continue;
        }
        let Some(program) = programs.iter().find(|p| p.setup == intent.setup) else {
            continue;
        };
        let Some(drill) = program
            .toolpaths
            .iter()
            .find(|p| p.op.0 == intent.operation && p.tool.0 == intent.tool)
        else {
            continue;
        };
        let requested = job
            .operations
            .iter()
            .find(|op| op.id == intent.operation)
            .and_then(|op| BREAKTHROUGH.get_resolved(&op.params))
            .and_then(Value::as_f64);
        let to_chart = holes.frame.frame.inverse();
        let chart = |p| to_chart.apply_point(PointIn::new(p)).into_inner();
        let axis = holes.frame.axis.get();
        let back_corner = Point3::select(
            axis.cmpge(Point3::ZERO),
            Point3::from_array(stock.min),
            Point3::from_array(stock.max),
        );
        let back = chart(back_corner).z;
        for (reference, site) in holes.sites() {
            let Some(exit) = reference.modeled_floor_z else {
                continue;
            };
            let target = reference.feature.as_ref().map_or_else(
                || WarningTarget::Operation(intent.operation.clone()),
                |id| WarningTarget::Feature(id.clone()),
            );
            let flagged = generic.contains_key(&target);
            if !site.hole.through && !flagged {
                continue;
            }
            let mouth = chart(site.hole.mouth);
            let point = point_height(site.cut_diameter_mm, holes.cuts.point_angle_rad);
            let tip = mouth.z - site.tip_travel_mm;
            let shoulder = tip + point;
            if !flagged && shoulder <= back + EPS {
                continue;
            }
            // A selected or already clear site need not occur in the program.
            let at_tip = site.hole.mouth - axis * site.tip_travel_mm;
            if !drill.spans.iter().any(|s| match s {
                Span::Cycle { axis: a, holes, .. } if (a.get() - axis).length() < EPS => holes
                    .iter()
                    .any(|h| (h.top - a.get() * h.depth).distance(at_tip) < EPS),
                Span::ConstantAxis { axis: a, moves } if (a.get() - axis).length() < EPS => moves
                    .iter()
                    .any(|m| m.kind == MoveKind::Plunge && m.curve.end().distance(at_tip) < EPS),
                _ => false,
            }) {
                continue;
            }
            let radius = site.cut_diameter_mm / 2.;
            let mode = match reference.stop {
                HoleStop::Feature | HoleStop::SelectedFloor => "Automatic",
                HoleStop::TipAtBottom => "Tip at bottom",
                HoleStop::Tip { .. } => "Explicit tip",
                HoleStop::FullDiameter { .. } => "Full diameter through",
                _ => continue,
            };
            let bottom = reference.bottom_z.unwrap_or(exit);
            let margin = bottom - shoulder;
            let extra = if matches!(reference.stop, HoleStop::Feature | HoleStop::SelectedFloor)
                && site.hole.through
                && let Some(wanted) = requested
                && margin + holes.cuts.axial_stock_mm + EPS < wanted
            {
                format!(
                    " Travel limited to {margin:+.3} mm past Bottom at full diameter ({wanted:.3} mm requested)."
                )
            } else {
                String::new()
            };
            let assessment = if shoulder <= back + EPS {
                "The planned drill reaches full diameter through the blank. Check the far-side feature separately.".to_owned()
            } else {
                let accepted =
                    paths.get_or_init(|| accepted_paths(job, library, programs, outcomes));
                let mut check = Column::new(
                    axis,
                    site.hole.mouth - axis * (mouth.z - back),
                    radius,
                    shoulder - back,
                );
                for path in accepted {
                    check.observe(path, drill, at_tip);
                }
                // Ordinary ports that an earlier cut already opened need
                // no new warning. Keep the measurement on an existing note.
                if !flagged && check.depth > check.shoulder + EPS && check.covered() {
                    continue;
                }
                check.assessment(stock, &job.stock, back, tip, point)
            };
            let message = format!(
                "{} drill frame X{:.3} Y{:.3} mm. {assessment} {mode} puts the tip at Z{tip:.3} and full Ø{:.3} at Z{shoulder:.3}.{extra}",
                program.work_offset, mouth.x, mouth.y, site.cut_diameter_mm
            );
            if let Some(index) = generic.remove(&target) {
                warnings[index].message = message;
            } else {
                warnings.push(PlanWarning {
                    code: PlanWarningCode::ThroughHoleShort,
                    target,
                    message,
                    name: None,
                });
            }
        }
    }
}

impl Column<'_> {
    fn assessment(&self, stock: Bounds, blank: &Stock, back: f64, tip: f64, point: f64) -> String {
        let (axis, radius) = (self.axis, self.radius);
        let shoulder = tip + point;
        let z = back + self.depth;
        let center = self.base + axis * self.depth;
        let extent = (Point3::ONE - axis * axis).max(Point3::ZERO).sqrt() * radius;
        let in_box = !matches!(blank, Stock::Round { .. } | Stock::Mesh { .. })
            && (center - extent)
                .cmpge(Point3::from_array(stock.min) - Point3::splat(EPS))
                .all()
            && (center + extent)
                .cmple(Point3::from_array(stock.max) + Point3::splat(EPS))
                .all();
        let overlap = z - shoulder;
        let covered = self.covered();
        let untouched = self.depth <= EPS && self.disks.is_empty();
        if covered && overlap > EPS {
            format!(
                "Planned {overlap:.3} mm full-diameter overlap with the {} cut (Z{z:.3} in this frame). Check both setups.",
                self.offset
            )
        } else if (covered || untouched) && overlap < -EPS && in_box && !self.uncertain {
            let cut = if untouched {
                format!("The blank extends to Z{back:.3} with no back cut")
            } else {
                format!("The {} cut reaches Z{z:.3} in this frame", self.offset)
            };
            let diameter = if point > 0. {
                2. * radius * ((z - tip) / point).clamp(0., 1.)
            } else {
                0.
            };
            format!(
                "Restricted exit. {cut}. Full diameter stops {:.3} mm short (opening Ø{diameter:.3} mm). Use a shorter drill point or remove more backing, then check the exit.",
                -overlap
            )
        } else {
            format!(
                "Exit unconfirmed. Full diameter stops {:.3} mm above the blank underside. Check the back cut across the whole bore or choose a shorter drill point.",
                shoulder - back
            )
        }
    }
}

// All depths here are measured from the rear support plane of the blank
// towards the drill spindle. The flutes at each observed pose must extend
// back to that plane. Coverage at the deepest cut then covers every plane
// along the way, including the centre where a drill point may never reach.
struct Column<'a> {
    axis: Point3,
    base: Point3,
    radius: f64,
    shoulder: f64,
    depth: f64,
    offset: &'a str,
    disks: Vec<(Point2, f64)>,
    uncertain: bool,
}

impl<'a> Column<'a> {
    fn new(axis: Point3, base: Point3, radius: f64, shoulder: f64) -> Self {
        Self {
            axis,
            base,
            radius,
            shoulder,
            depth: 0.,
            offset: "",
            disks: vec![],
            uncertain: false,
        }
    }

    fn observe(&mut self, cut: &Path<'a>, drill: &Toolpath, tip: Point3) {
        let Some(tool) = &cut.cutter else {
            self.uncertain = true;
            return;
        };
        let radius = tool.profile().max_radius();
        let length = tool.flute_length();
        let x = self.axis.any_orthonormal_vector();
        let y = self.axis.cross(x);
        let uv = |p: Point3| Point2::new(p.dot(x), p.dot(y));
        let limit = self.radius + radius + EPS;
        if cut.path.uses_wear_compensation() {
            self.uncertain = true;
            return;
        }
        for span in &cut.path.spans {
            match span {
                Span::Cycle { axis, holes, .. } => {
                    for hole in holes {
                        let end = hole.top - axis.get() * hole.depth;
                        if std::ptr::eq(cut.path, drill) && end.distance(tip) < EPS {
                            continue;
                        }
                        if axis.get().cross(self.axis).length() > 1e-12
                            || uv(end - self.base).length() <= limit
                        {
                            self.uncertain = true;
                        }
                    }
                }
                Span::ConstantAxis { axis, moves } => {
                    let facing = (axis.get() + self.axis).length() < 1e-12;
                    let parallel = (axis.get() - self.axis).length() < 1e-12;
                    if !facing && !parallel {
                        self.uncertain = true;
                        continue;
                    }
                    for mv in moves.iter().filter(|m| m.kind.is_cutting()) {
                        // Exclude this drill's own axial visits just as for
                        // a cycle. Other sites and other operations still count.
                        if parallel
                            && std::ptr::eq(cut.path, drill)
                            && mv.kind == MoveKind::Plunge
                            && matches!(mv.curve, chipwise_geom::Curve3::Line { from, to }
                                if uv(from-tip).length()<EPS && uv(to-tip).length()<EPS
                                    && (to-tip).dot(self.axis)>=-EPS)
                        {
                            continue;
                        }
                        // Bound every possible cut, including unsampled portions
                        // of arcs. False overlaps only make the result unknown.
                        let bounds = mv.curve.bounds();
                        let mid = (bounds.max + bounds.min) * 0.5 - self.base;
                        let half = (bounds.max - bounds.min) * 0.5;
                        let high = mid.dot(self.axis) + half.dot(self.axis.abs());
                        let low = mid.dot(self.axis) - half.dot(self.axis.abs());
                        if low > self.shoulder + length + EPS || high + length < -EPS {
                            continue;
                        }
                        let nearest =
                            uv(mid).abs() - Point2::new(half.dot(x.abs()), half.dot(y.abs()));
                        if nearest.max(Point2::ZERO).length_squared() > limit * limit {
                            continue;
                        }
                        if !facing {
                            self.uncertain |= low <= self.shoulder + EPS;
                            continue;
                        }
                        if high < self.depth - EPS {
                            continue;
                        }
                        if high > self.depth + EPS {
                            self.depth = high;
                            self.offset = cut.offset;
                            self.disks.clear();
                        }
                        if !matches!(tool.shape(), CutterShape::Flat { .. }) || high > length {
                            continue;
                        }
                        // Sampling creates witnesses only. A sparse curve can
                        // miss a proof, but cannot cover an uncut gap.
                        let distance = mv.curve.length();
                        let n = (distance / radius).ceil().clamp(1., 64.) as usize;
                        for i in 0..=n {
                            let p = mv.curve.point_at(distance * i as f64 / n as f64) - self.base;
                            if p.dot(self.axis) >= self.depth - EPS
                                && uv(p).length() <= limit
                                && self.disks.len() < 8192
                            {
                                self.disks.push((uv(p), radius));
                            }
                        }
                    }
                }
                Span::Event(_) | Span::Reposition { .. } => {}
                _ => self.uncertain = true,
            }
        }
    }

    fn covered(&self) -> bool {
        self.depth > EPS && self.tile(Point2::ZERO, self.radius, &mut 1024)
    }

    // A tile is either outside the requested disk, wholly inside a cutter
    // disk (its farthest corner fits), or must be proved by its children.
    fn tile(&self, center: Point2, half: f64, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let extent = Point2::splat(half);
        if (center.abs() - extent).max(Point2::ZERO).length() > self.radius + EPS
            || self
                .disks
                .iter()
                .any(|(point, r)| ((center - *point).abs() + extent).length() < r - EPS)
        {
            return true;
        }
        if half < EPS {
            return false;
        }
        let h = half * 0.5;
        [-h, h].into_iter().all(|x| {
            [-h, h]
                .into_iter()
                .all(|y| self.tile(center + Point2::new(x, y), h, budget))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_ring_can_still_leave_an_island() {
        let mut col = Column::new(Point3::Y, Point3::ZERO, 2., 1.);
        col.depth = 1.1;
        for i in 0..12 {
            let (sin, cos) = chipwise_trig::sin_cos(i as f64 * std::f64::consts::TAU / 12.);
            col.disks.push((Point2::new(cos, sin) * 1.5, 0.95));
        }
        assert!(!col.covered());
        col.disks.push((Point2::new(0.9, 0.), 1.));
        assert!(!col.covered());
        col.disks.push((Point2::ZERO, 1.));
        assert!(col.covered());
    }

    #[test]
    fn restriction_needs_positive_evidence_of_retained_stock() {
        let mut col = Column::new(Point3::X, Point3::ZERO, 2., 1.);
        col.depth = 0.8;
        col.disks.push((Point2::ZERO, 3.));
        let bounds = Bounds {
            min: [0., -3., -3.],
            max: [8., 3., 3.],
        };
        let stock = Stock::grown([0.; 3], [0.; 3]);
        let read = |col: &Column, bounds| col.assessment(bounds, &stock, 0., 0., 1.);
        assert!(read(&col, bounds).contains("Ø3.200"));
        assert!(
            read(
                &col,
                Bounds {
                    min: [0., -0.5, -3.],
                    ..bounds
                }
            )
            .contains("unconfirmed")
        );
        col.uncertain = true;
        assert!(read(&col, bounds).contains("unconfirmed"));
    }
}
