use chipwise_cam::{
    Part,
    engine::{NextPlanInput, OperationFrame},
};
use chipwise_camcore::pattern::PatternCtx;
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Point3, PointIn, Region2, Unit3, Vec3, VecIn,
    plane2d::{ClassifiedEdge2, EdgeKind as NativeEdgeKind, Seg2},
};
use chipwise_ops_prismatic::{
    adaptive::{
        AdaptiveSection, LevelFamily, PlanarBore, PlanarFloor, PlanarLevels, RoughingLevel,
        RoughingParams,
    },
    facing::CutDirection,
};
use serde_json::Value;

use crate::{
    clearance::PostedModel,
    section::{
        Approximation, Edge, EdgeKind, Level, Orientation, Polylines, RegionApproximation, Section,
    },
};

// Match the source section dump's declared curve discretization.
const SECTION_CHORD_MM: f64 = 0.01;
const FINISHING_LIMIT_FACTOR: f64 = 1.25;

pub(super) struct Recipe<'a> {
    pub frame: OperationFrame,
    pub params: RoughingParams,
    pub cut_feed: f64,
    pub entry_feed: f64,
    part: &'a chipwise_geom::TriMesh,
    floors: Vec<PlanarFloor>,
    bores: Vec<PlanarBore>,
}

pub(super) struct Scheduled {
    pub level: RoughingLevel,
    pub section: AdaptiveSection,
    pub source: &'static str,
}

impl<'a> Recipe<'a> {
    pub(super) fn resolve(input: &'a NextPlanInput<'a>) -> Result<Self, String> {
        if input.operation.orientation.is_some()
            || !input.geometry["roughing_region"].is_null()
            || !input.geometry["roughing_bores"].is_null()
        {
            return Err("This adapter accepts whole-blank fixed-axis roughing".into());
        }
        let frame = input.frame.clone()?;
        let part = input.part_mesh()?;
        let parameter = |key| super::resolved(input.operation, key);
        let number = |key| {
            parameter(key)
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| format!("Missing finite roughing setting {key}"))
        };
        if parameter("cut_direction") != "climb" {
            return Err("This adapter requires climb cutting".into());
        }
        let engagement = number("max_engagement_pct")?;
        if !(engagement > 0.0 && engagement <= 100.0) {
            return Err("Engagement must be in (0, 100] percent of diameter".into());
        }
        let params = RoughingParams {
            floor: number("floor_z_mm")?,
            stepdown: number("stepdown_mm")?,
            stepover: number("stepover_mm")?,
            radial_allowance: number("radial_allowance_mm")?,
            bottom_allowance: number("bottom_allowance_mm")?,
            max_engagement: 2.0 * (engagement / 100.0).sqrt().asin(),
            cut_direction: CutDirection::Climb,
        };
        let cut_feed = number("feed_mm_min")?;
        let entry_feed = number("plunge_mm_min")?;
        if cut_feed <= 0.0 || entry_feed <= 0.0 {
            return Err("Cut and entry feed must be positive".into());
        }
        let floors = input
            .geometry
            .get("flat_floor_levels")
            .map(|floors| serde_json::from_value(floors.clone()))
            .transpose()
            .map_err(|error| format!("Resolving roughing floors: {error}"))?
            .unwrap_or_default();
        let bores = reserved_bores(input.part, frame);
        Ok(Self {
            frame,
            params,
            cut_feed,
            entry_feed,
            part,
            floors,
            bores,
        })
    }

    pub(super) fn schedule(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Scheduled>, String> {
        if !matches!(ctx.cutter.shape(), CutterShape::Flat { .. })
            || !ctx.chart.uniform_metric()
            || ctx.chart.period().is_some()
        {
            return Err("Native adapter requires a planar chart and a flat end mill".into());
        }
        let planar = PlanarLevels { part: self.part };
        let family = planar.with_features(&self.bores, &self.floors, None);
        let base = family
            .levels(ctx, &self.params)
            .map_err(|e| e.to_string())?;
        let mut schedule = Vec::new();
        for level in base.iter().copied() {
            let section = family
                .section(ctx, level, &self.params)
                .map_err(|e| e.to_string())?;
            schedule.push(Scheduled {
                level,
                section,
                source: "base",
            });
        }
        let floors = family
            .floor_sections(ctx, &self.params, &base)
            .map_err(|e| e.to_string())?;
        schedule.extend(floors.into_iter().map(|(level, section)| Scheduled {
            level,
            section,
            source: "floor",
        }));
        schedule.sort_by(|a, b| {
            b.level
                .depth
                .total_cmp(&a.level.depth)
                .then(a.source.cmp(b.source))
                .then_with(|| b.level.top.total_cmp(&a.level.top))
        });
        Ok(schedule)
    }

    pub(super) fn stock_model(&self, ctx: &PatternCtx<'_>) -> Result<PostedModel, String> {
        let stock = ctx
            .stock
            .ok_or("Native roughing requires incoming StockView")?;
        let bounds = stock
            .clearance_bounds()
            .map_err(|error| error.to_string())?
            .ok_or("Incoming StockView has no conservative enclosure")?;
        let inverse = self.frame.frame.inverse();
        let mut blank_min = [f64::INFINITY; 3];
        let mut blank_max = [f64::NEG_INFINITY; 3];
        for x in [bounds.min.x, bounds.max.x] {
            for y in [bounds.min.y, bounds.max.y] {
                for z in [bounds.min.z, bounds.max.z] {
                    let point = inverse
                        .apply_point(PointIn::new(Point3::new(x, y, z)))
                        .into_inner();
                    for (i, coordinate) in point.to_array().into_iter().enumerate() {
                        blank_min[i] = blank_min[i].min(coordinate);
                        blank_max[i] = blank_max[i].max(coordinate);
                    }
                }
            }
        }
        if blank_min
            .iter()
            .zip(blank_max)
            .any(|(a, b)| !a.is_finite() || !b.is_finite() || *a >= b)
        {
            return Err("Incoming StockView has invalid chart bounds".into());
        }
        // The enclosure starts FULL. Stock cavities and prior swept columns
        // are never assumed clear on the strength of a bounding box.
        Ok(PostedModel {
            blank_min,
            blank_max,
            cut_feed_mm_min: self.cut_feed,
            entry_feed_mm_min: self.entry_feed,
            flute_length_mm: ctx.cutter.flute_length(),
        })
    }

    pub(super) fn level(
        &self,
        ctx: &PatternCtx<'_>,
        index: usize,
        scheduled: &Scheduled,
    ) -> Result<Level, String> {
        let native = &scheduled.section;
        if scheduled.level.top - scheduled.level.depth
            > ctx.cutter.flute_length() + ctx.tolerance.total()
        {
            return Err("Native roughing level exceeds flute reach".into());
        }
        let section = Section {
            orientation: Orientation::CcwOuterCwHoles,
            stock_polylines: polylines(&native.stock)?,
            removable_polylines: polylines(&native.removable)?,
            centre_domain_polylines: polylines(&native.centre_domain)?,
            wall_offset_polylines: polylines(&native.wall_offset)?,
            protected_polylines: polylines(&native.protected)?,
            protected_geometry: Some(approximation(&native.protected)),
            wall_geometry: Some(approximation(&native.wall_offset)),
            domain_geometry: Some(approximation(&native.centre_domain)),
            local_refinement: false,
            approach_stock_polylines: native.approach_stock.as_ref().map(polylines).transpose()?,
            edges: native.edges.iter().map(edge).collect::<Result<_, _>>()?,
        };
        let level = Level {
            level: index,
            top: scheduled.level.top,
            depth: scheduled.level.depth,
            tool_radius: ctx.cutter.profile().max_radius(),
            stepover: self.params.stepover,
            max_engagement_rad: self.params.max_engagement / FINISHING_LIMIT_FACTOR,
            section,
            // Wavefront proposes its own air entry or geometry-derived
            // enclosed entry. There is no imported floor sweep.
            before_path: Vec::new(),
        };
        level.validate(&level.before_path).map_err(str::to_owned)?;
        Ok(level)
    }
}

fn polylines(region: &Region2) -> Result<Polylines, String> {
    region
        .components()
        .iter()
        .flat_map(|component| std::iter::once(&component.outer).chain(&component.holes))
        .map(|contour| {
            contour
                .flatten(SECTION_CHORD_MM)
                .map(|polyline| polyline.points().iter().map(|p| p.to_array()).collect())
                .map_err(|e| e.to_string())
        })
        .collect()
}

fn approximation(region: &Region2) -> RegionApproximation {
    let native = region.approximation();
    RegionApproximation {
        approximation: Approximation {
            chord_error_mm: native.chord_error_mm,
            quantization_grid_mm: native.quantization_grid_mm,
        },
    }
}

fn edge(native: &ClassifiedEdge2) -> Result<Edge, String> {
    let kind = match native.kind {
        NativeEdgeKind::Open => EdgeKind::Open,
        NativeEdgeKind::Closed => EdgeKind::Closed,
        _ => return Err(format!("Unsupported roughing edge class {:?}", native.kind)),
    };
    let span = native.fraction.end - native.fraction.start;
    let count = match native.segment {
        Seg2::Line { .. } => 1,
        Seg2::Arc { from, center, .. } => {
            let radius = from.distance(center);
            let step = if SECTION_CHORD_MM >= radius {
                std::f64::consts::PI
            } else {
                4.0 * (SECTION_CHORD_MM / (2.0 * radius)).sqrt().asin()
            };
            (native.segment.sweep().abs() * span / step).ceil().max(1.0) as usize
        }
    };
    let points = (0..=count)
        .map(|i| {
            let fraction = if i == count {
                native.fraction.end
            } else {
                native.fraction.start + span * i as f64 / count as f64
            };
            native.segment.point_at(fraction).to_array()
        })
        .collect();
    Ok(Edge { kind, points })
}

fn vector(value: &Value) -> Option<Vec3> {
    let values = serde_json::from_value::<[f64; 3]>(value.clone()).ok()?;
    let vector = Vec3::from_array(values);
    vector.is_finite().then_some(vector)
}

fn reserved_bores(part: &Part, frame: OperationFrame) -> Vec<PlanarBore> {
    let inverse = frame.frame.inverse();
    let mut bores = Vec::new();
    for feature in part.analysis["features"].as_array().into_iter().flatten() {
        if feature["family"] != "holes" {
            continue;
        }
        let record = &feature["record"];
        let (Some(axis), Some(location), Some(diameter), Some(depth)) = (
            vector(&record["axis"]).and_then(Unit3::new),
            vector(&record["location"]),
            record["diameter"].as_f64(),
            record["depth"].as_f64(),
        ) else {
            continue;
        };
        let axis = inverse.apply_vec(VecIn::new(axis.get())).into_inner();
        if axis.truncate().length() > 1e-5 {
            continue;
        }
        let mouth = inverse.apply_point(PointIn::new(location)).into_inner();
        let mut steps: Vec<_> = record["outer_steps"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(["cbore", "spotface"].iter().map(|key| &record[*key]))
            .filter_map(|step| Some((step["diameter"].as_f64()?, step["depth"].as_f64()?)))
            .collect();
        steps.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut end = mouth.z;
        for (diameter, depth) in steps.into_iter().chain([(diameter, depth)]) {
            if !(diameter > 0.0 && depth > 0.0) {
                continue;
            }
            let next = end + axis.z * depth;
            bores.push(PlanarBore {
                centre: mouth.truncate(),
                radius: diameter / 2.0,
                top: end.max(next),
                bottom: end.min(next),
            });
            end = next;
        }
    }
    bores.sort_by(|a, b| {
        a.centre
            .x
            .total_cmp(&b.centre.x)
            .then(a.centre.y.total_cmp(&b.centre.y))
            .then(b.top.total_cmp(&a.top))
    });
    bores
}
