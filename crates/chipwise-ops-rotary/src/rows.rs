//! Rotary finishing rows placed from the cutter's own profile.
//!
//! The pattern never asks what kind of tool it has. It asks the profile two
//! questions: where the tool can sit, from a reach map of fixed-axis drops,
//! and how much a pair of neighbouring rows leaves standing between them,
//! from the profile's lowest height at each radius. Rows are as far apart as
//! the ridge limit allows, so a flat end mill on a round gets steps near its
//! width and a ball mill the small steps its tip needs.
//!
//! Each row is located pose by pose along fixed-axis drops, which are cheap
//! for any profile, and handed to the pipeline as explicit poses; its
//! clearance check still decides what is safe.

use chipwise_camcore::{
    chart::OffsetModel,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::{FingerprintHasher, OpInput, PlanEnv, PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::{LocateContact as Contact, LocateQuery, Locator};
use chipwise_cutter::Profile;
use chipwise_geom::{Point2, Point3, Unit3};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample};

use crate::reach::{Axis, ReachMap, ReachOptions};

/// Most rows one finish may hold.
const MAX_ROWS: usize = 20_000;
/// Deepest a tool-tip chord between two poses may dip below the arc it
/// stands for, in millimetres.
const POSE_SAGITTA_MM: f64 = 0.001;
/// Largest arc between poses on a row, in millimetres.
const POSE_ARC_MM: f64 = 0.5;
/// Most times a pair of poses is split.
const SPLIT_ROUNDS: usize = 8;
/// Height above the material at which a full turn's ramp starts, in mm.
const RAMP_START_MM: f64 = 0.5;
/// Points across a pair of rows at which the ridge is measured.
const RIDGE_SAMPLES: usize = 24;
/// Bisection steps when placing the next row.
const STEP_BISECTIONS: usize = 16;

/// The lowest height of a cutter profile at each distance from its axis, as
/// `[radius, height]` corners by increasing radius.
#[derive(Debug, Clone, PartialEq)]
pub struct Bottom(Vec<[f64; 2]>);

impl Bottom {
    /// The underside of a profile, from its tessellated meridian.
    pub fn of(profile: &Profile) -> Result<Self, String> {
        let points = profile.to_polyline(1e-4).map_err(|error| error.to_string())?;
        let mut corners: Vec<[f64; 2]> = Vec::new();
        let mut widest = 0.0_f64;
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if b.r <= widest {
                continue;
            }
            // Where this segment first passes the widest radius so far.
            let from = if a.r >= widest || b.r == a.r {
                [a.r.max(widest), a.z]
            } else {
                let t = (widest - a.r) / (b.r - a.r);
                [widest, a.z + (b.z - a.z) * t]
            };
            if corners.last() != Some(&from) {
                corners.push(from);
            }
            corners.push([b.r, b.z]);
            widest = b.r;
        }
        if corners.is_empty() {
            return Err("The cutter profile has no width.".into());
        }
        Ok(Self(corners))
    }

    /// The widest radius of the underside.
    pub fn radius(&self) -> f64 {
        self.0.last().map_or(0.0, |corner| corner[0])
    }

    /// The profile's lowest height at a distance from its axis, or `None`
    /// beyond its widest radius.
    pub fn at(&self, radius: f64) -> Option<f64> {
        let radius = radius.abs();
        let after = self.0.partition_point(|corner| corner[0] < radius);
        let [r1, z1] = *self.0.get(after)?;
        Some(match after.checked_sub(1).map(|before| self.0[before]) {
            Some([r0, z0]) if r1 > r0 => z0 + (z1 - z0) * (radius - r0) / (r1 - r0),
            _ => z1,
        })
    }

    /// The ridge two rows a step apart leave between them, in millimetres,
    /// with their tips at the two heights. Between the rows the surface is
    /// taken as the straight line between the tips. A gap the profile does
    /// not cover is infinite.
    pub fn ridge(&self, heights: [f64; 2], step: f64) -> f64 {
        let mut ridge = 0.0_f64;
        for index in 0..=RIDGE_SAMPLES {
            let at = step * index as f64 / RIDGE_SAMPLES as f64;
            let low = [
                self.at(at).map(|z| heights[0] + z),
                self.at(step - at).map(|z| heights[1] + z),
            ];
            let top = match low {
                [Some(a), Some(b)] => a.min(b),
                [Some(a), None] => a,
                [None, Some(b)] => b,
                [None, None] => return f64::INFINITY,
            };
            let surface = heights[0] + (heights[1] - heights[0]) * at / step;
            ridge = ridge.max(top - surface);
        }
        ridge
    }

    /// The largest step from `steps` whose ridge stays within the limit,
    /// given the tip height at a step from here.
    pub fn step(&self, limit: f64, [least, most]: [f64; 2], height: impl Fn(f64) -> f64) -> f64 {
        let here = height(0.0);
        let fits = |step: f64| self.ridge([here, height(step)], step) <= limit;
        if fits(most) {
            return most;
        }
        if !fits(least) {
            return least;
        }
        let (mut low, mut high) = (least, most);
        for _ in 0..STEP_BISECTIONS {
            let middle = 0.5 * (low + high);
            if fits(middle) {
                low = middle;
            } else {
                high = middle;
            }
        }
        low
    }
}

/// Finish the faces around the rotary axis in rows around it, placed from
/// the cutter's profile.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileFinish {
    /// First and last chart position along the axis, in millimetres.
    pub axial: [f64; 2],
    /// Chart arc where rows start, in millimetres.
    pub start_arc: f64,
    /// Chart arc a sector's rows run over, or `None` for whole turns. A
    /// whole turn is one continuous helix that starts with a turn of ramp.
    pub sweep: Option<f64>,
    /// Chart arc a sector's rows run on past its start and its end.
    pub run_off: [f64; 2],
    /// Tallest ridge left between rows, in millimetres.
    pub ridge: f64,
    /// Smallest and largest step between rows, in millimetres.
    pub steps: [f64; 2],
    /// Chart level of the material surface a full turn's ramp starts above.
    pub top_level: f64,
    /// Chart level outside the part, where every drop starts.
    pub outside: f64,
    /// The faces to finish. Poses touching other faces are not cut.
    pub faces: Vec<u32>,
}

/// One located pose on a row.
#[derive(Debug, Clone, Copy)]
struct Located {
    /// Chart arc and axial position.
    arc: f64,
    along: f64,
    /// The point on the axis the drop starts from, and its direction.
    base: Point3,
    normal: Unit3,
    contact: Contact,
}

impl ProfileFinish {
    fn error(ctx: &PatternCtx<'_>, kind: PlanErrorKind, message: impl Into<String>) -> PlanError {
        PlanError::new(ctx.op, Stage::Pattern, None, kind, message)
    }

    /// Positions of the rows along the axis, from the reach map.
    pub fn rows(&self, map: &ReachMap, bottom: &Bottom) -> Result<Vec<f64>, String> {
        let [first, last] = self.axial;
        let [least, most] = self.steps;
        if !(least > 0.0 && least <= most && self.ridge > 0.0) {
            return Err("Give a positive ridge limit and steps.".into());
        }
        let pitch = (map.axial[1] - map.axial[0]) / (map.rows - 1).max(1) as f64;
        let height = |column: usize, along: f64| {
            let at = ((along - map.axial[0]) / pitch).clamp(0.0, (map.rows - 1) as f64);
            let row = (at.floor() as usize).min(map.rows.saturating_sub(2));
            let t = at - row as f64;
            let [a, b] = [map.at(row, column), map.at((row + 1).min(map.rows - 1), column)];
            a.radius + (b.radius - a.radius) * t
        };
        let wanted = |column: usize, along: f64| {
            let at = ((along - map.axial[0]) / pitch).round() as usize;
            map.at(at.min(map.rows - 1), column)
                .face
                .is_some_and(|face| self.faces.contains(&face))
        };
        let mut rows = vec![first];
        let mut at = first;
        while at < last {
            if rows.len() > MAX_ROWS {
                return Err(format!(
                    "This tool needs more than {MAX_ROWS} rows for a {:.2} mm ridge.",
                    self.ridge
                ));
            }
            let step = (0..map.columns)
                .filter(|&column| wanted(column, at))
                .map(|column| {
                    bottom.step(self.ridge, [least, most], |step| {
                        height(column, at + step)
                    })
                })
                .fold(most, f64::min);
            at = (at + step).min(last);
            // A sliver of a row at the end joins the last full step.
            if last - at < 0.25 * least {
                at = last;
            }
            rows.push(at);
        }
        Ok(rows)
    }

    /// Located poses along a path through `(axial position, chart arc)`
    /// corners, split where neighbouring poses rise or fall steeply.
    fn locate(
        &self,
        ctx: &PatternCtx<'_>,
        locator: &Locator<'_>,
        reference: f64,
        corners: &[[f64; 2]],
    ) -> Result<Vec<Located>, PlanError> {
        let radius = reference + self.outside;
        let widest = (8.0 * POSE_SAGITTA_MM / radius).sqrt() * radius;
        let spacing = widest.min(POSE_ARC_MM);
        let mut stations = Vec::new();
        for pair in corners.windows(2) {
            let ([u0, a0], [u1, a1]) = (pair[0], pair[1]);
            let length = (a1 - a0).abs().max((u1 - u0).abs());
            let count = (length / spacing).ceil().max(1.0) as usize;
            for index in usize::from(!stations.is_empty())..=count {
                let t = index as f64 / count as f64;
                stations.push([u0 + (u1 - u0) * t, a0 + (a1 - a0) * t]);
            }
        }
        let mut located = self.drop(ctx, locator, reference, &stations)?;
        // Split a pair where the part between them stands above their chord.
        let mut pending: Vec<usize> = (1..located.len()).collect();
        for _ in 0..SPLIT_ROUNDS {
            pending.retain(|&index| {
                let (a, b) = (located[index - 1], located[index]);
                (a.arc - b.arc).abs().max((a.along - b.along).abs()) > 1e-3
            });
            if pending.is_empty() {
                break;
            }
            let middles: Vec<[f64; 2]> = pending
                .iter()
                .map(|&index| {
                    let (a, b) = (located[index - 1], located[index]);
                    [0.5 * (a.along + b.along), 0.5 * (a.arc + b.arc)]
                })
                .collect();
            let middles = self.drop(ctx, locator, reference, &middles)?;
            let mut next = Vec::new();
            let mut inserted = 0;
            for (&index, middle) in pending.iter().zip(middles) {
                let at = index + inserted;
                let (a, b) = (located[at - 1], located[at]);
                let chord = 0.5 * (a.contact.t + b.contact.t);
                if middle.contact.t - chord > POSE_SAGITTA_MM {
                    located.insert(at, middle);
                    next.extend([at, at + 1]);
                    inserted += 1;
                }
            }
            pending = next;
        }
        Ok(located)
    }

    /// Drop the tool in toward the axis at each `(axial position, chart arc)`.
    fn drop(
        &self,
        ctx: &PatternCtx<'_>,
        locator: &Locator<'_>,
        reference: f64,
        stations: &[[f64; 2]],
    ) -> Result<Vec<Located>, PlanError> {
        let failed = |stage, message: String| {
            PlanError::new(ctx.op, stage, None, PlanErrorKind::InvalidInput, message)
        };
        let queries = stations
            .iter()
            .map(|&[along, arc]| {
                let lifted = ctx
                    .chart
                    .lift(Point2::new(along, arc), 0.0)
                    .map_err(|error| failed(Stage::Chart, error.to_string()))?;
                let base = lifted.point - lifted.normal.get() * reference;
                Ok((
                    base,
                    lifted.normal,
                    LocateQuery::axial(base, lifted.normal, 0.0, reference + self.outside),
                ))
            })
            .collect::<Result<Vec<_>, PlanError>>()?;
        ctx.cancellation.check(ctx.op, Stage::Contact)?;
        let batch: Vec<LocateQuery> = queries.iter().map(|query| query.2).collect();
        locator
            .locate_batch(&batch)
            .into_iter()
            .zip(stations)
            .zip(queries)
            .map(|((contact, &[along, arc]), (base, normal, _))| {
                Ok(Located {
                    arc,
                    along,
                    base,
                    normal,
                    contact: contact.map_err(|error| failed(Stage::Contact, error.to_string()))?,
                })
            })
            .collect()
    }

    fn poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message: String| Self::error(ctx, PlanErrorKind::InvalidInput, message);
        let Some(OffsetModel::Cylinder { radius: reference }) = ctx.chart.offset_model() else {
            return Err(invalid("Rotary finishing needs a cylinder chart.".into()));
        };
        let [first, last] = self.axial;
        if !(first.is_finite() && last.is_finite() && first < last) {
            return Err(invalid(
                "Give the axial range as two increasing positions.".into(),
            ));
        }
        let period = std::f64::consts::TAU * reference;
        let sweep = self.sweep.filter(|sweep| *sweep < period);
        let bottom = Bottom::of(env.assembly.cutter().profile()).map_err(invalid)?;
        let locator = Locator::from_profile(
            env.part_bvh,
            env.assembly.profile(),
            job.allowance,
            &env.tolerance,
        )
        .map(|locator| locator.with_backend(env.scene.backend()))
        .map_err(|error| invalid(error.to_string()))?;
        // The reach map over the band, with room for the cutter at each end.
        // Points on the axis, below the chart's reference radius.
        let on_axis = |along: f64| {
            ctx.chart
                .lift(Point2::new(along, 0.0), 0.0)
                .map(|lifted| (lifted.point - lifted.normal.get() * reference, lifted.normal))
                .map_err(|error| invalid(error.to_string()))
        };
        let ((origin, seam), (along, _)) = (on_axis(0.0)?, on_axis(1.0)?);
        let direction = Unit3::new(along - origin)
            .ok_or_else(|| invalid("The chart has no axis.".into()))?;
        let cutter = bottom.radius();
        let map = ReachMap::build(
            &locator,
            env.part,
            &Axis {
                origin,
                direction,
                seam,
            },
            &ReachOptions {
                axial: [first - cutter, last + cutter],
                spacing: (0.25 * cutter).clamp(0.1, 0.5),
                outside: reference + self.outside,
            },
        )
        .map_err(invalid)?;
        // Only the map's columns over the rows' own arc steer the step.
        let rows = self
            .rows(&self.over(&map, reference, sweep), &bottom)
            .map_err(|message| Self::error(ctx, PlanErrorKind::ToleranceNotAchievable, message))?;
        let mut pieces: Vec<(Vec<Located>, bool)> = Vec::new();
        match sweep {
            None => {
                // A turn of ramp, a ring, a helix through every row and a
                // ring, turning one way throughout.
                let start = self.start_arc;
                let mut corners = vec![[rows[0], start], [rows[0], start + period]];
                for (index, &row) in rows.iter().enumerate().skip(1) {
                    corners.push([row, start + period * (1 + index) as f64]);
                }
                let end = corners.last().unwrap()[1];
                corners.push([last, end + period]);
                let ramp = self.locate(ctx, &locator, reference, &[[first, start - period], [first, start]])?;
                let cut = self.locate(ctx, &locator, reference, &corners)?;
                pieces.push((self.ramp(ramp, reference), true));
                pieces.push((cut, false));
            }
            Some(sweep) => {
                // Arcs to and fro across the sector, each its own pass.
                let [before, after] = self.run_off;
                let (start, end) = (self.start_arc - before, self.start_arc + sweep + after);
                for (index, &row) in rows.iter().enumerate() {
                    let arc = if index % 2 == 0 {
                        [[row, start], [row, end]]
                    } else {
                        [[row, end], [row, start]]
                    };
                    pieces.push((self.locate(ctx, &locator, reference, &arc)?, false));
                }
            }
        }
        let faces = env.part.face_of();
        let mut passes = Vec::new();
        for (located, ramp) in pieces {
            let mut samples: Vec<PoseSample> = Vec::new();
            let flush = |samples: &mut Vec<PoseSample>, passes: &mut Vec<Pass>| {
                let taken = std::mem::take(samples);
                if taken.len() >= 2 {
                    let mut info = PassInfo::cut(passes.len() as u32, self.top_level.min(0.0));
                    info.prepared_entry = ramp;
                    passes.push(Pass::Poses {
                        info,
                        samples: taken,
                    });
                }
            };
            for pose in located {
                let face = pose
                    .contact
                    .touched
                    .then_some(pose.contact.triangle)
                    .flatten()
                    .and_then(|triangle| faces.get(triangle as usize))
                    .map(|face| face.0);
                // The ramp cuts the material above whatever face it is over.
                if !ramp && !face.is_some_and(|face| self.faces.contains(&face)) {
                    flush(&mut samples, &mut passes);
                    continue;
                }
                let kind = if ramp { MoveKind::Ramp } else { MoveKind::Cut };
                samples.push(PoseSample {
                    tip: pose.base + pose.normal.get() * pose.contact.t,
                    axis: pose.normal,
                    kind: if samples.is_empty() { MoveKind::Cut } else { kind },
                    feed: Feed::PerMinute(if ramp { job.feeds.ramp } else { job.feeds.cut }),
                    contact: pose.contact.cc_normal.filter(|_| pose.contact.touched).map(
                        |normal| chipwise_toolpath::Contact {
                            point: pose.contact.cc_point,
                            normal,
                        },
                    ),
                    tag: MoveTag::default(),
                });
            }
            flush(&mut samples, &mut passes);
        }
        if passes.is_empty() {
            return Err(Self::error(
                ctx,
                PlanErrorKind::NoMaterialRemaining,
                "The tool touches none of the picked faces from around the rotary axis.",
            ));
        }
        Ok(passes)
    }

    /// A turn of ramp from above the material down onto the first ring:
    /// each pose at the higher of the part and the ramp.
    fn ramp(&self, located: Vec<Located>, reference: f64) -> Vec<Located> {
        let count = located.len().max(2) - 1;
        let top = reference + self.top_level.max(0.0) + RAMP_START_MM;
        located
            .into_iter()
            .enumerate()
            .map(|(index, mut pose)| {
                let height = top + (pose.contact.t - top) * index as f64 / count as f64;
                pose.contact.t = pose.contact.t.max(height);
                pose
            })
            .collect()
    }

    /// The reach map limited to the columns over the rows' arc.
    fn over(&self, map: &ReachMap, reference: f64, sweep: Option<f64>) -> ReachMap {
        let Some(sweep) = sweep else {
            return map.clone();
        };
        let period = std::f64::consts::TAU * reference;
        let keep: Vec<usize> = (0..map.columns)
            .filter(|&column| {
                let arc = period * column as f64 / map.columns as f64;
                (arc - self.start_arc).rem_euclid(period) <= sweep
            })
            .collect();
        ReachMap {
            axial: map.axial,
            rows: map.rows,
            columns: keep.len().max(1),
            cells: (0..map.rows)
                .flat_map(|row| keep.iter().map(move |&column| map.at(row, column)))
                .collect(),
        }
    }
}

impl Pattern for ProfileFinish {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        Err(Self::error(
            ctx,
            PlanErrorKind::InvalidInput,
            "Rotary finishing needs the part to place its rows.",
        ))
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        Some(self.poses(ctx, job, env))
    }

    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-profile-finish");
        for value in [
            self.axial[0],
            self.axial[1],
            self.start_arc,
            self.run_off[0],
            self.run_off[1],
            self.ridge,
            self.steps[0],
            self.steps[1],
            self.top_level,
            self.outside,
        ] {
            h.write_f64(value);
        }
        if let Some(sweep) = self.sweep {
            h.write_str("sector");
            h.write_f64(sweep);
        }
        for face in &self.faces {
            h.write_f64(f64::from(*face));
        }
    }
}

