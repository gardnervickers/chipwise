//! Run the shared raster and chord certificate in section-attached units.

use crate::section::{Edge, EdgeKind, Level, Orientation, Point, Polylines, Section, segments};

use super::super::{
    FrontMode, Planned,
    field::Polygon,
    fronts_pde::area,
    geometry::{add, distance, dot, left, lerp, scale, sub, unit},
    plan_section,
};

// The shared certificate's distance tolerances are calibrated in these units.
const CERTIFICATE_RADIUS: f64 = 6.0;
const QUANTUM: f64 = CERTIFICATE_RADIUS / (1_u64 << 32) as f64;

#[derive(Clone, Copy)]
pub(super) struct Chart {
    origin: Point,
    axis: Point,
    units: f64,
}

pub(in super::super) fn plan_in_chart(
    level: &Level,
    mode: FrontMode,
    stock: Option<&crate::clearance::ClearedColumns>,
) -> Result<Planned, String> {
    level.validate(&level.before_path)?;
    let Some(chart) = Chart::new(level) else {
        if super::level_track::enabled() {
            return Ok(Planned::section_gap(
                level,
                "no resolved intrinsic chart for level tracking".into(),
                std::time::Instant::now(),
            ));
        }
        // Without a resolved chart the regular planner records a lattice gap
        // if it cannot resolve the centre domain.
        let mut level = level.clone();
        super::wall::clean_dump(&mut level);
        return super::inventory::section(level.level, || plan_section(&level, mode, None, None));
    };
    // The chart is free to rotate. Rank its routes with planar costs.
    // The tracker plans once, so its thin wall spans need the scheduled
    // check on that first plan as well as its tracked chords.
    let tracking = super::level_track::enabled();
    let arrivals = Some(super::arrival::Replay::new(
        level,
        stock,
        chart,
        mode.schedule_arrivals || (tracking && stock.is_some()),
    )?);
    let mut local = chart.map_level(level);
    let stepper = (super::stepper::enabled() || tracking)
        .then(|| super::stepper::Search::new(&local, chart, stock))
        .transpose()?;
    super::wall::clean_dump(&mut local);
    let mut plan = crate::eval::with_posted_model(None, || {
        super::inventory::section(level.level, || {
            super::crossings::with_frame(level, chart, || {
                plan_section(&local, mode, arrivals, stepper)
            })
        })
    })?;
    for point in &mut plan.after_path {
        [point.x, point.y] = chart.world(point.xy());
        point.z_chart_depth *= chart.units;
    }
    for notice in &mut plan.fallbacks {
        notice.location = chart.world(notice.location);
    }
    for gap in &mut plan.gaps {
        gap.location = chart.world(gap.location);
        gap.area_mm2 *= chart.units.powi(2);
    }
    for finish in &mut plan.finish_stretches {
        finish.from = chart.world(finish.from);
        finish.to = chart.world(finish.to);
        finish.length_mm *= chart.units;
    }
    plan.finish_stretch_mm *= chart.units;
    if let Some(stats) = &mut plan.wavefront {
        stats.map_trace(|point| chart.world(point));
    }
    Ok(plan)
}

pub(crate) fn cleaned_wall_offsets(level: &Level) -> Option<Polylines> {
    let chart = Chart::new(level);
    let mut local = chart.map_or_else(|| level.clone(), |chart| chart.map_level(level));
    if !super::wall::clean_dump(&mut local) {
        return None;
    }
    let mut walls = local.section.wall_offset_polylines;
    if let Some(chart) = chart {
        for p in walls.iter_mut().flatten() {
            *p = chart.world(*p);
        }
    }
    Some(walls)
}

pub(super) fn intrinsic_axis(level: &Level) -> Option<Point> {
    Chart::new(level).map(|chart| chart.axis)
}

pub(in crate::plan) fn certificate_frame(level: &Level) -> Option<crate::eval::Frame> {
    Chart::new(level).map(Chart::certificate_frame)
}

impl Chart {
    pub(super) fn certificate_frame(self) -> crate::eval::Frame {
        crate::eval::Frame::intrinsic(self.origin, self.axis, self.units, QUANTUM)
    }

    fn new(level: &Level) -> Option<Self> {
        let section = &level.section;
        let units = level.tool_radius / CERTIFICATE_RADIUS;
        let blank = &section.stock_polylines;
        let edges = segments(blank);
        let perimeter: f64 = edges.clone().map(|(a, b)| distance(a, b)).sum();
        if !perimeter.is_finite() || perimeter <= 0.0 {
            return None;
        }
        let origin = edges.clone().fold([0.0; 2], |mean, (a, b)| {
            add(mean, scale(lerp(a, b, 0.5), distance(a, b) / perimeter))
        });
        // The longest blank edges supply undirected candidate axes. Rank
        // their complete projected geometry, independently of ring order.
        let length = edges
            .clone()
            .map(|(a, b)| distance(a, b))
            .reduce(f64::max)?;
        let mut best = None;
        for (a, b) in edges.filter(|&(a, b)| distance(a, b) >= length - QUANTUM * units) {
            let axis = unit(sub(b, a));
            for axis in [axis, scale(axis, -1.0)] {
                let chart = Self {
                    origin,
                    axis,
                    units,
                };
                let key = chart.signature(level);
                if best.as_ref().is_none_or(|(prior, _)| key < *prior) {
                    best = Some((key, chart));
                }
            }
        }
        best.map(|(_, chart)| chart)
    }

    fn signature(self, level: &Level) -> Vec<Vec<[[i64; 2]; 2]>> {
        let section = &level.section;
        let point = |p| self.local(p).map(|v| (v / QUANTUM).round() as i64);
        let mut key: Vec<_> = [
            &section.stock_polylines,
            &section.centre_domain_polylines,
            &section.removable_polylines,
            &section.wall_offset_polylines,
            &section.protected_polylines,
        ]
        .into_iter()
        .chain(section.approach_stock_polylines.iter())
        .map(|rings| {
            let mut edges: Vec<_> = segments(rings)
                .map(|(a, b)| {
                    let mut ends = [point(a), point(b)];
                    ends.sort_unstable();
                    ends
                })
                .collect();
            edges.sort_unstable();
            edges
        })
        .collect();
        if let Some(pose) = level.before_path.first() {
            let pose = point(pose.xy());
            key.push(vec![[pose; 2]]);
        }
        key
    }

    pub(super) fn local(self, p: Point) -> Point {
        let d = sub(p, self.origin);
        [dot(d, self.axis), dot(d, left(self.axis))]
            .map(|v| (v / self.units / QUANTUM).round() * QUANTUM)
    }

    pub(super) fn world(self, p: Point) -> Point {
        let offset = add(scale(self.axis, p[0]), scale(left(self.axis), p[1]));
        add(self.origin, scale(offset, self.units))
    }

    pub(super) fn local_length(self, mm: f64) -> f64 {
        mm / self.units
    }

    pub(super) fn world_pose(self, mut p: crate::section::PathPoint) -> crate::section::PathPoint {
        [p.x, p.y] = self.world(p.xy());
        p.z_chart_depth *= self.units;
        p
    }

    fn map_level(self, level: &Level) -> Level {
        let s = &level.section;
        let rings = |input: &Polylines| {
            input
                .iter()
                .map(|ring| ring.iter().map(|&p| self.local(p)).collect())
                .collect()
        };
        let filled = |input| {
            let mut mapped = rings(input);
            normalize_winding(&mut mapped);
            mapped
        };
        let mut mapped = Level {
            level: level.level,
            top: level.top / self.units,
            depth: level.depth / self.units,
            tool_radius: level.tool_radius / self.units,
            stepover: level.stepover / self.units,
            max_engagement_rad: level.max_engagement_rad,
            toolpath_tolerance_mm: level.toolpath_tolerance_mm,
            section: Section {
                orientation: Orientation::CcwOuterCwHoles,
                protected_geometry: s.protected_geometry,
                wall_geometry: s.wall_geometry,
                domain_geometry: s.domain_geometry,
                stock_polylines: filled(&s.stock_polylines),
                removable_polylines: filled(&s.removable_polylines),
                centre_domain_polylines: filled(&s.centre_domain_polylines),
                wall_offset_polylines: rings(&s.wall_offset_polylines),
                protected_polylines: filled(&s.protected_polylines),
                local_refinement: s.local_refinement,
                approach_stock_polylines: s.approach_stock_polylines.as_ref().map(filled),
                edges: s
                    .edges
                    .iter()
                    .map(|edge| Edge {
                        kind: match edge.kind {
                            EdgeKind::Open => EdgeKind::Open,
                            EdgeKind::Closed => EdgeKind::Closed,
                        },
                        points: edge.points.iter().map(|&p| self.local(p)).collect(),
                    })
                    .collect(),
            },
            before_path: level
                .before_path
                .iter()
                .copied()
                .map(|mut p| {
                    [p.x, p.y] = self.local(p.xy());
                    p.z_chart_depth /= self.units;
                    p
                })
                .collect(),
        };
        mapped.section.scale_approximation(self.units.recip());
        mapped
    }
}

fn normalize_winding(rings: &mut Polylines) {
    let areas: Vec<_> = rings.iter().map(|ring| area(ring)).collect();
    let polygons: Vec<_> = rings
        .iter()
        .map(|ring| Polygon::new(std::slice::from_ref(ring)))
        .collect();
    for (ring, &size) in rings.iter_mut().zip(&areas) {
        if size == 0.0 {
            continue;
        }
        let depth = areas
            .iter()
            .zip(&polygons)
            .filter(|(other, polygon)| {
                other.abs() > size.abs() && ring.iter().all(|&p| polygon.contains(p))
            })
            .count();
        // Nesting sets the role. Winding encodes it for the shared nonzero fill.
        if (size > 0.0) != (depth % 2 == 0) {
            ring.reverse();
        }
    }
}
