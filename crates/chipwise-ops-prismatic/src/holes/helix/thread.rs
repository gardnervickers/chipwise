//! Cylindrical thread helices and tangent leads in the setup plane.

use std::f64::consts::TAU;

use chipwise_camcore::{
    pattern::Pass,
    pipeline::{OpInput, PlanEnv, PlanError, Stage},
};
use chipwise_geom::{Vec2, plane2d::Seg2};
use chipwise_toolpath::MoveKind;

use super::{Chain, Cut, CutMode, MAX_SEGMENTS, invalid, push_pass};
use crate::holes::ThreadMillForm;

pub(super) fn passes(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    cut: &Cut,
    segment_count: &mut usize,
    passes: &mut Vec<Pass>,
) -> Result<(), PlanError> {
    let CutMode::ThreadMill {
        pilot_orbit,
        finish_orbit,
        feed,
        settings,
    } = cut.mode
    else {
        return Ok(());
    };
    let pitch = feed.pitch_mm;
    let bottom = cut.tip_level;
    let top = match settings.form {
        ThreadMillForm::SinglePoint => cut.mouth_level,
        ThreadMillForm::MultiForm => {
            if bottom + env.assembly.cutter().flute_length() + env.tolerance.total()
                < cut.mouth_level
            {
                return Err(invalid(
                    job,
                    Some(cut.mouth),
                    "The multi-form tool cannot cover the full thread depth in one turn.",
                ));
            }
            bottom + pitch
        }
    };
    let (start, end) = if settings.top_down {
        (top, bottom)
    } else {
        (bottom, top)
    };
    // Axial rise and positive rotation have the same sign for a right-hand
    // helix. For a clockwise spindle, positive rotation is internal climb.
    let ccw = settings.top_down == settings.left_hand;
    let signed_turn = if ccw { TAU } else { -TAU };
    let turns = (end - start).abs() / pitch;
    // Ignore roundoff from subtracting two absolute chart levels at an
    // integer number of turns. The final segment still ends at exact depth.
    let steps = (turns - 1e-10).ceil();
    let segments_per_pass = steps + 2.0;
    let count = settings
        .radial_passes
        .saturating_add(settings.spring_passes);
    let segments = segments_per_pass * count as f64;
    if !turns.is_finite() || turns <= 1e-10 || segments > (MAX_SEGMENTS - *segment_count) as f64 {
        return Err(invalid(
            job,
            Some(cut.mouth),
            "The thread pitch and depth need an unsupported number of helical segments.",
        ));
    }
    *segment_count += segments as usize;
    let steps = steps as usize;
    for pass in 1..=count {
        env.cancellation.check(&job.op, Stage::Pattern)?;
        let radius = if pass >= settings.radial_passes {
            finish_orbit
        } else {
            let share = pass as f64 / settings.radial_passes as f64;
            pilot_orbit + (finish_orbit - pilot_orbit) * share
        };
        let center = cut.center;
        let start_at = center + Vec2::X * radius;
        // An outside lead turns opposite the helix. Its near end is
        // tangent to the cutting circle. The far end clears the crest by
        // a cutter radius, even on the deepest pass and at a partial turn.
        let lead_end = |point| {
            if settings.external {
                center + (point - center) * ((pilot_orbit + feed.cutter_diameter_mm / 2.) / radius)
            } else {
                center
            }
        };
        let entry = lead_end(start_at);
        let mut path = Chain::new(start);
        path.push(
            Seg2::Arc {
                from: entry,
                to: start_at,
                center: entry + (start_at - entry) / 2.0,
                ccw: ccw != settings.external,
            },
            start,
            MoveKind::Lead,
        );
        let mut at = start_at;
        for step in 1..=steps {
            env.cancellation.check(&job.op, Stage::Pattern)?;
            let sweep = (turns - (step - 1) as f64).min(1.0);
            let finish = if (sweep - 1.0).abs() < 1e-10 {
                start_at
            } else {
                let (sin, cos) = (signed_turn * sweep).sin_cos();
                center + Vec2::new(cos, sin) * radius
            };
            let level = if step == steps {
                end
            } else {
                start + pitch.copysign(end - start) * step as f64
            };
            path.push(
                Seg2::Arc {
                    from: at,
                    to: finish,
                    center,
                    ccw,
                },
                level,
                MoveKind::Cut,
            );
            at = finish;
        }
        let exit = lead_end(at);
        path.push(
            Seg2::Arc {
                from: at,
                to: exit,
                center: exit + (at - exit) / 2.0,
                ccw: ccw != settings.external,
            },
            end,
            MoveKind::Lead,
        );
        let local = feed
            .at_radius(job.feeds.cut, radius)
            .map_err(|error| invalid(job, Some(cut.mouth), error.to_string()))?;
        for intent in &mut path.intents {
            let rate = if intent.kind == Some(MoveKind::Lead) {
                job.feeds.lead.min(local)
            } else {
                local
            };
            intent.feed = Some(chipwise_toolpath::Feed::PerMinute(rate));
        }
        push_pass(passes, end, path.finish());
    }
    Ok(())
}
