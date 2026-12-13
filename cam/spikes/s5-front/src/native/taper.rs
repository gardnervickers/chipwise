//! Candidate depth-first schedules for a single, continuously nested pocket.

use std::sync::Arc;

use chipwise_geom::{Aabb2, BooleanOp, Contour2, OffsetOptions, Point2, Region2, Seg2};
use chipwise_ops_prismatic::adaptive::RefinementKind;
use chipwise_stockview::PlaneSection;

use crate::{
    Point,
    section::{Level, PathPoint},
};

use super::inputs::{Scheduled, ScheduledSource};

pub(super) struct TrialSlab {
    pub(super) floor_target: Region2,
    pub(super) core: Option<Scheduled>,
    pub(super) first_remaining: usize,
    pub(super) bounds: Aabb2,
    /// Ascending cuts against the stock left by the floor and preceding cuts.
    pub(super) walls: Vec<Scheduled>,
}

/// Locate the base level immediately after the current slab's fine cuts.
pub(super) fn base_after(schedule: &[Scheduled], first: usize) -> Option<usize> {
    let ScheduledSource::Refinement { slab, .. } = schedule.get(first)?.source else {
        return None;
    };
    for (index, cut) in schedule.iter().enumerate().skip(first + 1) {
        match cut.source {
            ScheduledSource::Refinement { slab: next, .. } if next == slab => {}
            ScheduledSource::Base { slab: next } if next == slab => return Some(index),
            _ => return None,
        }
    }
    None
}

/// The caller retains the original order for a refused trial. The base level
/// also cuts any other components at that depth. Only these wall cuts are
/// localized to the pocket that has a continuous centre domain through the
/// slab. A branch, split, shift outside its parents, or disappearing floor
/// leaves the existing top-down schedule in place.
pub(super) fn candidate(
    base: &Scheduled,
    fine: &[Scheduled],
    radius: f64,
    tolerance: f64,
) -> Option<TrialSlab> {
    let ScheduledSource::Base { slab } = base.source else {
        return None;
    };
    if fine.is_empty()
        || !fine.iter().all(|cut| {
            cut.source
                == ScheduledSource::Refinement {
                    slab,
                    kind: RefinementKind::Taper,
                }
                && cut.level.depth > base.level.depth
                && cut.level.depth < base.level.top
                && cut.section.centre_domain.components().len() == 1
        })
    {
        return None;
    }
    let options = OffsetOptions {
        tolerance_mm: (tolerance / 20.0).min(0.005),
    };
    let mut domains = fine.iter().map(|cut| &cut.section.centre_domain);
    let mut upper = domains.next()?;
    for lower in domains {
        if !subset(lower, upper, options)? {
            return None;
        }
        upper = lower;
    }
    // The deepest fine cut must have exactly one continuation at the base.
    // A base component that merely overlaps the fine cut is not its core.
    let mut floor = None;
    for component in base.section.centre_domain.components() {
        if !component.outer.bounds().intersects(&upper.bounds()) {
            continue;
        }
        let contours = std::iter::once(component.outer.clone())
            .chain(component.holes.iter().cloned())
            .collect();
        let region = Region2::from_contours(contours, options.tolerance_mm).ok()?;
        let overlap = intersection(&region, upper, options)?;
        if overlap.components().is_empty() {
            continue;
        }
        if floor.is_some() || !subset(&region, upper, options)? {
            return None;
        }
        floor = Some(region);
    }
    let floor_target = target(base, &floor?, radius, options)?;
    if floor_target.components().is_empty() {
        return None;
    }
    let walls = fine
        .iter()
        .rev()
        .map(|cut| {
            let mut cut = cut.clone();
            cut.section.removable = target(&cut, &cut.section.centre_domain, radius, options)?;
            Some(cut)
        })
        .collect::<Option<Vec<_>>>()?;
    let bounds = walls.iter().fold(floor_target.bounds(), |bounds, wall| {
        bounds.union(&wall.section.removable.bounds())
    });
    Some(TrialSlab {
        floor_target,
        core: None,
        first_remaining: fine.len() + 1,
        bounds,
        walls,
    })
}

impl TrialSlab {
    /// Try the middle axial division once when the complete depth-first
    /// order cannot qualify. The original lower part of the slab follows
    /// from the deeper boundary of this smaller core, in ordinary order.
    pub(super) fn intermediate(&self, original: &[Scheduled]) -> Option<Self> {
        let fine = self.walls.len();
        if fine < 3 {
            return None;
        }
        let pivot = fine / 2;
        let mut core = self.walls[fine - 1 - pivot].clone();
        core.level.top = original.last()?.level.top;
        Some(Self {
            floor_target: core.section.removable.clone(),
            core: Some(core),
            first_remaining: pivot + 1,
            bounds: self.bounds,
            walls: self.walls[fine - pivot..].to_vec(),
        })
    }
}

fn target(
    cut: &Scheduled,
    domain: &Region2,
    radius: f64,
    options: OffsetOptions,
) -> Option<Region2> {
    let reach = domain.offset(radius, options).ok()?.region;
    intersection(&reach, &cut.section.removable, options)
}

fn subset(inner: &Region2, outer: &Region2, options: OffsetOptions) -> Option<bool> {
    Some(
        inner
            .boolean(outer, BooleanOp::Difference, options)
            .ok()?
            .region
            .components()
            .is_empty(),
    )
}

fn intersection(a: &Region2, b: &Region2, options: OffsetOptions) -> Option<Region2> {
    Some(a.boolean(b, BooleanOp::Intersection, options).ok()?.region)
}

/// Walk each legal centre ring in its material-right direction. Rotate
/// the sequence to start nearest the preceding guided cut.
pub(super) fn wall_contours(level: &Level, tail: Option<PathPoint>, pitch: f64) -> Vec<Vec<Point>> {
    let closed: Vec<_> = level
        .section
        .centre_domain_polylines
        .iter()
        .filter_map(|ring| {
            let mut points = ring.clone();
            points.dedup();
            if points.first() == points.last() {
                points.pop();
            }
            (points.len() >= 3).then_some(points)
        })
        .collect();
    let contour = |ring: &[Point]| {
        let lines = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(&a, &b)| Seg2::Line {
                from: Point2::from_array(a),
                to: Point2::from_array(b),
            })
            .collect();
        Contour2::new(lines, true, crate::tolerance::POSTED_TOLERANCE_MM).ok()
    };
    let Some(domain) = closed
        .iter()
        .map(|ring| contour(ring))
        .collect::<Option<Vec<_>>>()
        .and_then(|rings| {
            Region2::from_contours(rings, crate::tolerance::POSTED_TOLERANCE_MM).ok()
        })
    else {
        return Vec::new();
    };
    let angle = level
        .max_engagement_rad
        .min((1.0 - level.stepover / level.tool_radius).acos());
    let width = level.tool_radius * (1.0 - angle.cos());
    let inset = width + pitch;
    // Roll outward along the wall, keeping the change in transverse
    // offset small compared with the permitted angular engagement.
    let run = inset / (0.25 * angle).tan();
    closed
        .into_iter()
        .filter_map(|ring| {
            let mut points: Vec<_> = ring.into_iter().map(Point2::from_array).collect();
            if let Some(tail) = tail {
                let tail = Point2::from_array(tail.xy());
                let start = (0..points.len()).min_by(|&a, &b| {
                    points[a]
                        .distance_squared(tail)
                        .total_cmp(&points[b].distance_squared(tail))
                })?;
                points.rotate_left(start);
            }
            let count = points.len();
            let mut lead = Vec::new();
            let mut walked = 0.0;
            let mut reached = 0;
            for index in 0..count {
                let here = points[index];
                let prior = points[(index + count - 1) % count];
                let next = points[(index + 1) % count];
                if index > 0 {
                    walked += here.distance(prior);
                }
                if walked >= run {
                    reached = index;
                    lead.push(here);
                    break;
                }
                let inside = (next - prior).try_normalize()?.perp();
                lead.push(here + inside * inset * (1.0 - walked / run));
            }
            let contained = reached > 0
                && lead.windows(2).all(|chord| {
                    let seg = Seg2::Line {
                        from: chord[0],
                        to: chord[1],
                    };
                    domain
                        .segment_intervals(seg)
                        .ok()
                        .is_some_and(|intervals| intervals.as_slice() == [0.0..1.0])
                });
            if contained {
                points.rotate_left(reached);
            } else {
                lead.clear();
                lead.push(points[0]);
            }
            lead.extend(points.iter().copied().cycle().skip(1).take(count));
            Some(lead.into_iter().map(|point| point.to_array()).collect())
        })
        .collect()
}

pub(super) struct CoverageObservation {
    pub(super) excess_mm3: f64,
    pub(super) max_mm: f64,
    pub(super) slices: Vec<(f64, Arc<PlaneSection>)>,
}

impl CoverageObservation {
    pub(super) fn no_worse_than(&self, old: &Self, tolerance: f64) -> bool {
        let timing = std::env::var_os("CHIPWISE_CAM_TIMINGS").is_some();
        if !self.excess_mm3.is_finite()
            || !self.max_mm.is_finite()
            || !old.excess_mm3.is_finite()
            || !old.max_mm.is_finite()
            || self.excess_mm3 > old.excess_mm3
            || self.max_mm > old.max_mm
            || self.slices.len() != old.slices.len()
        {
            if timing {
                eprintln!(
                    "adaptive taper stock comparison: excess {:.6} vs {:.6} mm³, maximum {:.6} vs {:.6} mm, sections {} vs {}",
                    self.excess_mm3,
                    old.excess_mm3,
                    self.max_mm,
                    old.max_mm,
                    self.slices.len(),
                    old.slices.len(),
                );
            }
            return false;
        }
        let options = OffsetOptions {
            tolerance_mm: (tolerance / 20.0).min(0.005),
        };
        self.slices.iter().zip(&old.slices).all(|((depth, now), (old_depth, old))| {
            if depth.to_bits() != old_depth.to_bits() {
                return false;
            }
            if now.region == old.region {
                return true;
            }
            let difference = old.region.offset(tolerance, options).ok().and_then(|grown| {
                now.region.boolean(&grown.region, BooleanOp::Difference, options).ok()
            });
            match difference {
                Some(result) if result.region.components().is_empty() => true,
                Some(result) => {
                    if timing {
                        eprintln!(
                            "adaptive taper stock comparison: additional {:.6} mm² at chart depth {:.6}, bounds {:?}",
                            result.region.area(), depth, result.region.bounds(),
                        );
                        for component in result.region.components().iter().take(8) {
                            eprintln!("adaptive taper extra component bounds {:?}", component.outer.bounds());
                        }
                    }
                    false
                }
                None => {
                    if timing {
                        eprintln!("adaptive taper stock comparison: unresolved section at chart depth {depth:.6}");
                    }
                    false
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use chipwise_geom::Point2;
    use chipwise_ops_prismatic::adaptive::{AdaptiveSection, RoughingLevel};

    use super::*;

    fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
        Region2::rectangle(Point2::new(x0, y0), Point2::new(x1, y1)).unwrap()
    }

    fn cut(top: f64, depth: f64, domain: Region2, source: ScheduledSource) -> Scheduled {
        let blank = rectangle(-20.0, -20.0, 20.0, 20.0);
        Scheduled {
            level: RoughingLevel { top, depth },
            source,
            section: AdaptiveSection {
                stock: blank.clone(),
                approach_stock: None,
                removable: blank,
                centre_domain: domain,
                edges: Vec::new(),
                protected: Region2::default(),
                wall_offset: Region2::default(),
            },
        }
    }

    #[test]
    fn one_nested_pocket_runs_an_ascending_local_wall_schedule() {
        let regular = ScheduledSource::Refinement {
            slab: 1,
            kind: RefinementKind::Taper,
        };
        let sequence = [
            cut(6.0, 4.0, rectangle(-8.0, -6.0, 8.0, 6.0), regular),
            cut(4.0, 2.0, rectangle(-7.0, -5.0, 7.0, 5.0), regular),
            cut(
                6.0,
                0.0,
                rectangle(-6.0, -4.0, 6.0, 4.0),
                ScheduledSource::Base { slab: 1 },
            ),
        ];
        assert_eq!(base_after(&sequence, 0), Some(2));
        let trial = candidate(&sequence[2], &sequence[..2], 1.0, 0.01).unwrap();
        assert_eq!(trial.walls[0].level.depth, 2.0);
        assert_eq!(trial.walls[1].level.depth, 4.0);
        assert!(trial.floor_target.area() < trial.walls[0].section.removable.area());
        assert!(trial.walls[1].section.removable.area() < sequence[0].section.removable.area());

        let mut floor = sequence[2].clone();
        floor.section.centre_domain = Region2::default();
        assert!(candidate(&floor, &sequence[..2], 1.0, 0.01).is_none());
        floor.section.centre_domain = rectangle(5.0, -4.0, 12.0, 4.0);
        assert!(candidate(&floor, &sequence[..2], 1.0, 0.01).is_none());

        let mut terminal = sequence[..2].to_vec();
        terminal[1].source = ScheduledSource::Refinement {
            slab: 1,
            kind: RefinementKind::Terminal,
        };
        assert!(candidate(&sequence[2], &terminal, 1.0, 0.01).is_none());
    }

    #[test]
    fn intermediate_core_keeps_the_lower_refinements_in_original_order() {
        let mut ordinary: Vec<_> = (1..=5)
            .map(|index| {
                let depth = 6.0 - f64::from(index);
                let half_width = depth + 3.0;
                cut(
                    depth + 1.0,
                    depth,
                    rectangle(-half_width, -half_width, half_width, half_width),
                    ScheduledSource::Refinement {
                        slab: 0,
                        kind: RefinementKind::Taper,
                    },
                )
            })
            .collect();
        ordinary.push(cut(
            6.0,
            0.0,
            rectangle(-2.0, -2.0, 2.0, 2.0),
            ScheduledSource::Base { slab: 0 },
        ));
        let complete = candidate(&ordinary[5], &ordinary[..5], 1.0, 0.01).unwrap();
        let variant = complete.intermediate(&ordinary).unwrap();
        let core = variant.core.unwrap();
        assert_eq!(
            core.level,
            RoughingLevel {
                top: 6.0,
                depth: 3.0
            }
        );
        assert_eq!(
            variant
                .walls
                .iter()
                .map(|cut| cut.level.depth)
                .collect::<Vec<_>>(),
            [4.0, 5.0]
        );
        assert_eq!(
            ordinary[variant.first_remaining..]
                .iter()
                .map(|cut| cut.level.depth)
                .collect::<Vec<_>>(),
            [2.0, 1.0, 0.0]
        );
    }

    #[test]
    fn narrow_material_in_a_different_location_fails_coverage_comparison() {
        let observation = |region, excess_mm3, max_mm| CoverageObservation {
            excess_mm3,
            max_mm,
            slices: vec![(0.0, Arc::new(PlaneSection { region }))],
        };
        let prior = observation(rectangle(-20.0, 0.0, 20.0, 0.2), 5.0, 0.5);
        let thinner = observation(rectangle(-20.0, 0.0, 20.0, 0.1), 3.0, 0.4);
        assert!(thinner.no_worse_than(&prior, 0.05));

        let shifted = observation(rectangle(-20.0, 0.3, 20.0, 0.4), 3.0, 0.4);
        assert!(!shifted.no_worse_than(&prior, 0.05));
        let extra = observation(rectangle(-20.0, 0.0, 20.0, 0.2), 6.0, 0.4);
        assert!(!extra.no_worse_than(&prior, 0.05));
    }
}
