use chipwise_cam::{
    Part,
    engine::{NextPlanInput, OperationFrame},
};
use chipwise_camcore::pattern::PatternCtx;
use chipwise_cutter::CutterShape;
use chipwise_geom::{Point2, Point3, PointIn, Region2, Rigid, Unit3, Vec3, VecIn};
use chipwise_ops_prismatic::{
    adaptive::{
        AdaptiveSection, LevelFamily, PlanarBore, PlanarFloor, PlanarLevels, RoughingLevel,
        RoughingParams, refined_sections,
    },
    facing::CutDirection,
};
use serde_json::Value;

use crate::{
    clearance::PostedModel,
    section::{Level, Polylines, Section},
};

// Match the source section dump's declared curve discretization.
const SECTION_CHORD_MM: f64 = 0.01;

pub(super) struct Recipe<'a> {
    pub frame: OperationFrame,
    pub params: RoughingParams,
    pub cut_feed: f64,
    pub entry_feed: f64,
    /// Feed for helix and ramp entries.
    pub ramp_feed: f64,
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
        // A ramp feed set on the toolpath; without one it ramps at the
        // plunge feed, as before.
        let ramp_feed = parameter("ramp_mm_min")
            .as_f64()
            .filter(|feed| feed.is_finite() && *feed > 0.0)
            .unwrap_or(entry_feed);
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
            ramp_feed,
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
        let stepped = family
            .levels(ctx, &self.params)
            .map_err(|e| e.to_string())?;
        let base = self.levels_through_floors(ctx, &stepped);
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
        let sections: Vec<_> = schedule
            .iter()
            .map(|scheduled| &scheduled.section)
            .collect();
        let refined = refined_sections(ctx, &family, &self.params, &base, &sections)
            .map_err(|e| e.to_string())?;
        schedule.extend(refined.into_iter().map(|(level, section)| Scheduled {
            level,
            section,
            source: "additional",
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

    /// Axial levels that land on every flat floor, with even steps of at
    /// most the stepdown between one floor and the next.
    ///
    /// Stepping evenly from top to bottom and then adding a cut at each
    /// floor puts two levels a hair apart whenever a step happens to fall
    /// just past a floor, and the floor is cut twice. Floors are levels the
    /// part demands, so they are fixed first and the steps fitted between.
    fn levels_through_floors(
        &self,
        ctx: &PatternCtx<'_>,
        stepped: &[RoughingLevel],
    ) -> Vec<RoughingLevel> {
        let (Some(first), Some(last)) = (stepped.first(), stepped.last()) else {
            return Vec::new();
        };
        let (top, bottom) = (first.top, last.depth);
        let tolerance = ctx.tolerance.total();
        let merge = (tolerance / 5.0)
            .min(self.params.bottom_allowance / 4.0)
            .max(1e-6);
        let mut stops: Vec<f64> = self
            .floors
            .iter()
            .map(|floor| floor.z + self.params.bottom_allowance)
            .filter(|depth| *depth < top - merge && *depth > bottom + merge)
            .collect();
        stops.sort_by(|a, b| b.total_cmp(a));
        stops.dedup_by(|deeper, shallower| *shallower - *deeper <= merge);
        stops.push(bottom);
        let mut levels = Vec::new();
        let mut from = top;
        for stop in stops {
            let steps = ((from - stop) / self.params.stepdown - 1e-9)
                .ceil()
                .max(1.0);
            for k in 1..=steps as usize {
                let depth = if k == steps as usize {
                    stop
                } else {
                    from - (from - stop) * k as f64 / steps
                };
                let top = levels
                    .last()
                    .map_or(top, |level: &RoughingLevel| level.depth);
                levels.push(RoughingLevel { depth, top });
            }
            from = stop;
        }
        levels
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

    /// Everything the incoming stock holds above the plane at `depth`,
    /// projected onto it, with the outline's sampling error.
    pub(super) fn stock_above(
        &self,
        ctx: &PatternCtx<'_>,
        depth: f64,
    ) -> Result<(Polylines, f64), String> {
        let stock = ctx
            .stock
            .ok_or("Native roughing requires incoming StockView")?;
        let lift = |at| ctx.chart.lift(at, depth).map_err(|err| err.to_string());
        let centre = lift(Point2::ZERO)?;
        let x = Unit3::new(lift(Point2::X)?.point - centre.point).ok_or("Invalid chart X axis")?;
        let y = Unit3::new(lift(Point2::Y)?.point - centre.point).ok_or("Invalid chart Y axis")?;
        let frame = Rigid::from_axes(centre.point, x, y, 1e-8).map_err(|err| err.to_string())?;
        let pitch = ctx.tolerance.total().min(0.1);
        let above = stock
            .section_above(&frame, pitch)
            .map_err(|err| err.to_string())?;
        Ok((polylines(&above.region)?, pitch))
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
            stock_polylines: polylines(&native.stock)?,
            removable_polylines: polylines(&native.removable)?,
            centre_domain_polylines: polylines(&native.centre_domain)?,
            wall_offset_polylines: polylines(&native.wall_offset)?,
            protected_polylines: polylines(&native.protected)?,
        };
        let level = Level {
            level: index,
            top: scheduled.level.top,
            depth: scheduled.level.depth,
            tool_radius: ctx.cutter.profile().max_radius(),
            stepover: self.params.stepover,
            max_engagement_rad: self.params.max_engagement,
            section,
        };
        level.validate(&[]).map_err(str::to_owned)?;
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
