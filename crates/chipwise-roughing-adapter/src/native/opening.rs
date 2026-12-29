//! Bind the first real pass to a prepared column. A failed proposal has
//! neither advanced stock nor written any motion into the schedule.
use super::*;
use chipwise_cam::intent::PreparedStart;
use chipwise_geom::{Point2, Point3, PointIn, Region2, Seg2};
use chipwise_stockview::CuttingBand;

impl LivePattern<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_level(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
        level: &Level,
        wall: bool,
        heights: drive::Heights<'_>,
        model: PostedModel,
        prepared: &mut prepared::Schedule,
        axial_scope: Option<chipwise_geom::Aabb2>,
        start: PreparedStart,
    ) -> Result<(LevelPlan, PathPoint), String> {
        let [x, y] = start.xy;
        let frame = &self.recipe.goal.frame;
        let lift = |z| {
            frame
                .frame
                .apply_point(PointIn::new(Point3::new(x, y, z)))
                .into_inner()
        };
        let column = CuttingBand {
            from: lift(heights.above_blank),
            to: lift(level.depth),
            axis: frame.axis,
            radius_mm: level.tool_radius,
            low_mm: 0.,
            high_mm: model.flute_length_mm,
        };
        if !judge
            .stock()
            .material_bounds()
            .is_some_and(|bounds| bounds.contains_point(column.to))
        {
            return Err("The selected start lies outside the stock bounds.".into());
        }
        check_column(
            column,
            &self.recipe.cutting.collars,
            heights.above_blank - level.depth,
            judge.stock(),
            ctx.tolerance.total(),
        )?;
        // Never borrow a proposal keyed solely by the section. The opening
        // affects the order and direction of the very first engagement.
        let plan = crate::level::plan_from(
            level,
            wall,
            heights.entry_error,
            Some(start.xy),
            &|| ctx.cancellation.is_cancelled(),
            &|points, link| heights.level_seconds(level, points, link),
        )
        .map_err(|_| "No clear straight approach from the opening to a cutting front was found.")?;
        let Some(cut) = plan.passes.first().filter(|p| p.len() >= 2) else {
            return Err("There is no first cut at this level.".into());
        };
        if plan
            .entries
            .first()
            .is_some_and(|entry| entry.before_pass == 0)
        {
            return Err("A cutting ramp would be needed before the first pass.".into());
        }
        // The centre domain follows remaining material. Air in a pilot
        // need not be in that domain. Check the actual authored limits
        // independently for the entire low approach.
        let goal = self.recipe.goal;
        let allowed = |region: &Region2, inside| permitted(region, start.xy, cut[0], inside);
        let within_target = match &goal.picks {
            Some(picks) => picks
                .region_at(level.depth)
                .is_some_and(|region| allowed(region, true)),
            None => goal
                .region
                .as_ref()
                .is_none_or(|region| allowed(region, true)),
        };
        if !within_target
            || goal
                .centre_limit
                .as_ref()
                .is_some_and(|region| !allowed(region, true))
        {
            return Err("The approach crosses a machining limit.".into());
        }
        for exclusion in &goal.keep_outs {
            let shadow = exclusion
                .at(level.depth)
                .map_err(|_| "Could not resolve the keep-out at the first cutting level.")?;
            if shadow.is_some_and(|(centres, _)| !allowed(&centres, false)) {
                return Err("The approach crosses a keep-out.".into());
            }
        }
        let tail = drive::enter(start.xy, level, heights, cut, |path| {
            self.recipe.check_landing(ctx, judge, level, None, path)?;
            prepared.offer(judge, None, path, level.level, 0, frame, model, axial_scope)
        })?;
        Ok((plan, tail))
    }
}

// Prove the entire column, including the cutter's flat bottom. A drill
// point reaching below the first level can still leave a narrow cone.
fn check_column(
    column: CuttingBand,
    collars: &[(f64, f64)],
    rise: f64,
    stock: &dyn chipwise_stockview::StockView,
    tolerance: f64,
) -> Result<(), &'static str> {
    if !column.proves_clear(stock, tolerance) {
        return Err(
            "The cutter column is not proven clear in incoming stock. Check the opening diameter, depth and operation order.",
        );
    }
    // Each collar sweeps from its lowest pose up through the top of
    // stock. Bound that union at the final tip pose, up to safe height.
    for &(height, radius) in collars {
        if height < rise
            && !(CuttingBand {
                from: column.to,
                low_mm: height,
                high_mm: rise,
                radius_mm: radius,
                ..column
            })
            .proves_clear(stock, tolerance)
        {
            return Err(
                "The shank or holder does not have a proven clear approach through incoming stock.",
            );
        }
    }
    Ok(())
}

fn permitted(region: &Region2, site: Point, first: Point, inside: bool) -> bool {
    let from = Point2::from_array(site);
    let to = Point2::from_array(first);
    if from == to {
        let distance = region.signed_clearance(from);
        return if inside {
            distance >= 0.
        } else {
            distance < 0.
        };
    }
    let Ok(spans) = region.segment_intervals(Seg2::Line { from, to }) else {
        return false;
    };
    if inside {
        spans.as_slice() == [0.0..1.0]
    } else {
        spans.is_empty()
    }
}

#[test]
fn a_clear_cutter_column_still_needs_room_for_the_holder() {
    use chipwise_geom::{Aabb3, Unit3};
    let stock = chipwise_stockview::box_snapshot(
        Aabb3 {
            min: Point3::new(3., -1., 0.),
            max: Point3::new(6., 1., 9.),
        },
        0.1,
    )
    .unwrap();
    let cutter = CuttingBand {
        from: Point3::new(0., 0., 12.),
        to: Point3::new(0., 0., 0.),
        axis: Unit3::Z,
        radius_mm: 2.,
        low_mm: 0.,
        high_mm: 6.,
    };
    let check =
        |holder: f64| check_column(cutter, &[(6., 2.), (holder, 5.)], 12., stock.as_ref(), 0.01);
    check(10.).unwrap();
    assert!(check(8.).unwrap_err().contains("holder"));
}

#[test]
fn a_clear_start_cannot_cross_a_selected_limit_or_keep_out() {
    let fence = Region2::rectangle(Point2::new(-1., -1.), Point2::new(1., 1.)).unwrap();
    assert!(permitted(&fence, [0., 0.], [0.9, 0.], true));
    assert!(!permitted(&fence, [0., 0.], [1.1, 0.], true));
    assert!(!permitted(&fence, [-2., 0.], [2., 0.], false));
    assert!(permitted(&fence, [-2., 2.], [2., 2.], false));
}
