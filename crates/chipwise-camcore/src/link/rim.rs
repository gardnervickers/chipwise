//! Optional approach to the top of a wall-side finishing plunge.

use chipwise_cutter::CutterShape;
use chipwise_stockview::Region;
use chipwise_toolpath::MoveKind;

use super::{
    EntrySelection, EntryStyle, LeadStyle,
    check::{Checks, Motion},
    entry::Access,
    runway,
};
use crate::pipeline::{MoveFeeds, PlanError, PlanErrorKind, ResolvedPass, stats};

/// A travel column plus a short ramp replaces the upper, rim-cutting drop.
/// Price the lateral displacement of the transfer at link feed as well.
/// A feed edit must keep this decision or replan the connection.
fn saves_time(checks: &Checks<'_, '_, '_>, height: f64, run: f64, rise: f64) -> bool {
    let cheaper = move |feeds: MoveFeeds| {
        let original = height / feeds.ramp;
        let candidate =
            (height - rise + run) / feeds.link + chipwise_trig::hypot(run, rise) / feeds.ramp;
        candidate < original
    };
    let accept = cheaper(checks.job.feeds);
    if let Some(log) = &checks.options.runtime.timing_log {
        log.keep(move |now| cheaper(now) == accept);
    }
    accept
}

/// The ramp projects onto the stroke and ends above the skin. Even though
/// the flat cutter will cover that projection, its core must stay clear
/// throughout the ramp. The original plunge and stroke stay intact.
pub(super) fn approach<T>(
    checks: &Checks<'_, '_, '_>,
    pass: &ResolvedPass,
    drop: &Access,
    mut connect: impl FnMut(&Access) -> Result<Option<T>, PlanError>,
) -> Result<Option<T>, PlanError> {
    let options = checks.options;
    let Some(angle) = options.transfers.drop_approach_angle else {
        return Ok(None);
    };
    let cutter = checks.env.assembly.cutter();
    let (Some(view), CutterShape::Flat { diameter }, [upper, plunge]) =
        (checks.incoming_stock, cutter.shape(), drop.moves.as_slice())
    else {
        return Ok(None);
    };
    if checks.finish_stock.is_none()
        || checks.virtual_stock
        || checks.entry_screen.is_some()
        || pass.info.prepared_entry
        || pass.info.wear.is_some()
        || pass.split_before.is_some()
        || pass.samples.iter().any(|p| p.kind != MoveKind::Cut)
        || options.leads.inbound.iter().any(|s| *s != LeadStyle::None)
        || options.entry.styles.contains(&EntryStyle::Plunge)
    {
        return Ok(None);
    }
    let Some((along, length)) = runway::open_row(pass, plunge.end()) else {
        return Ok(None);
    };
    let axis = plunge.axis;
    let radius = diameter / 2.0;
    let core = radius - options.transfers.drop_beside_stock_rim.min(0.4 * radius);
    let height = upper.curve.length();
    // Try a radius inside, then a diameter for an oblique wall. Stay in
    // the near half of the stroke and reserve half the descent for travel.
    let slope = chipwise_trig::tan(angle);
    let cap = 0.5 * length.min(height).min(height / slope);
    let margin = checks.travel_margin(options.stock.margin);
    let mut test = |run: f64| -> Result<Option<T>, PlanError> {
        let rise = run * slope;
        if run <= 2.0 * margin || !saves_time(checks, height, run, rise) {
            return Ok(None);
        }
        let shift = along.get() * run;
        let high = upper.start().tip + shift;
        let shoulder = upper.end().tip;
        let low = shoulder + shift + axis.get() * rise;
        let (Some(column), Some(ramp)) = (
            Motion::line(high, low, axis, MoveKind::Link),
            Motion::line(low, shoulder, axis, MoveKind::Ramp),
        ) else {
            return Ok(None);
        };
        stats::link_candidate();
        let clear = |from, to, radius, flute| {
            view.proves_clear(
                &Region::FlatCutterSweep {
                    from,
                    to,
                    axis,
                    radius,
                    flute,
                },
                1e-6,
            )
        };
        let flute = cutter.flute_length();
        // Cheap cutter-only screens precede the full assembly and scene
        // checks. A missing or inconclusive certificate keeps the old drop.
        let offset = axis.get() * margin;
        if !clear(
            high - offset,
            low - offset,
            radius + margin,
            flute + 2.0 * margin,
        ) || !clear(low, shoulder, core, flute)
            || !checks.exterior_transfer(&[column])?
            || !checks.station_air(column.start(), options.stock.margin)?
            || checks.entry_fit(plunge.end(), &[ramp, *plunge])? != Some(true)
            || !runway::within_limits(checks, &[ramp, *plunge], pass.info.id)?
        {
            return Ok(None);
        }
        connect(&Access {
            start: column.start(),
            moves: vec![column, ramp, *plunge],
            selection: EntrySelection::RampToDrop,
        })
    };
    for run in [radius.min(cap), diameter.min(cap)] {
        match test(run) {
            Ok(None) => {}
            Err(error) if error.kind == PlanErrorKind::CollisionUnresolved => {}
            result => return result,
        }
        if run == cap {
            break;
        }
    }
    Ok(None)
}
