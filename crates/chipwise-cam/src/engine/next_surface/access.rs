//! Access policy for fixed-axis surface finishing. All patterns supply the
//! same contact pieces to the linker, in the part frame. The operation
//! never grants permission to rough a way in just by choosing a ball mill.

use super::super::{
    PlanOperation,
    leads::shape_set,
    spec::params::{
        ALLOW_FINISH_RAMPS, FINISH_END, FINISH_LEADS, FINISH_START, Param, finish_lead_default,
    },
};
use super::{
    EntryStyle, LeadRecord, Leads, LinkOptions, OrderingMode, Point3, SurfaceFinish, Value,
    entry_ramp_angle, set_entry_ramp_angle,
};
use chipwise_camcore::link::LeadStyle;

pub(super) struct FinishAccess {
    start: Option<Point3>,
    end: Option<Point3>,
    ramp: Option<f64>,
    leads: Ends,
}

enum Ends {
    Auto(f64),
    Custom(Leads),
    None,
}

pub(super) fn ramps_enabled(op: PlanOperation<'_>) -> Result<bool, String> {
    ALLOW_FINISH_RAMPS
        .get(op.overrides())
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| "Allow cutting ramps must be on or off.".to_owned())
        })
        .transpose()
        .map(|x| x.unwrap_or(false))
}

impl FinishAccess {
    pub(super) fn read(op: PlanOperation<'_>, tool: &Value) -> Result<Self, String> {
        let point = |param: &Param<Value>| {
            param
                .get(op.overrides())
                .map(|p| {
                    serde_json::from_value::<[f64; 3]>(p.clone())
                        .ok()
                        .map(Point3::from_array)
                        .filter(|p| p.is_finite())
                        .ok_or_else(|| format!("{} must be a point on the part.", param.key()))
                })
                .transpose()
        };
        let mode = match FINISH_LEADS.get(op.overrides()) {
            Some(v) => v
                .as_str()
                .ok_or("Choose Automatic, Custom or None for leads.")?,
            None => finish_lead_default(op.kind(), shape_set(|key| op.overrides().get(key))),
        };
        let radius = || {
            tool["diameter"]
                .as_f64()
                .filter(|d| d.is_finite() && *d > 0.)
                .map(|d| d * 0.5)
                .ok_or("A surface finish needs a positive tool diameter.")
        };
        let leads = match mode {
            "auto" => Ends::Auto(radius()?),
            "none" => Ends::None,
            "custom" => Ends::Custom(Leads::of(op, Leads::default_radius(radius()?))?),
            _ => return Err("Choose Automatic, Custom or None for leads.".to_string()),
        };
        Ok(Self {
            start: point(&FINISH_START)?,
            end: point(&FINISH_END)?,
            ramp: ramps_enabled(op)?
                .then(|| entry_ramp_angle(op))
                .transpose()?,
            leads,
        })
    }

    pub(super) fn configure(
        &self,
        options: &mut LinkOptions,
        finish: &SurfaceFinish,
    ) -> Option<LeadRecord> {
        let levels = matches!(
            options.schedule.ordering,
            OrderingMode::ByDepth | OrderingMode::ByRegion
        );
        let both = matches!(
            finish,
            SurfaceFinish::SteepShallow {
                steep: Some(_),
                shallow: Some(_),
                ..
            }
        );
        // A hybrid has just one start (steep) and one end (shallow).
        if !both || levels {
            options.schedule.preferred_start = self.start;
        }
        if !both || !levels {
            options.schedule.preferred_end = self.end;
        }
        options.schedule.allow_reseam = levels
            || (matches!(finish, SurfaceFinish::Scallop { .. })
                && (options.schedule.ordering != OrderingMode::AsGiven
                    || self.start.or(self.end).is_some()));
        options.entry.disable_fixture_ramps = true;
        options
            .entry
            .styles
            .sort_by_key(|style| !matches!(style, EntryStyle::FromOutsideStock { .. }));
        if let Some(angle) = self.ramp {
            options
                .entry
                .styles
                .retain(|style| !matches!(style, EntryStyle::Plunge));
            set_entry_ramp_angle(&mut options.entry.styles, angle.to_radians());
        } else {
            options.entry.local_ramp_starts = false;
            options
                .entry
                .styles
                .retain(|style| matches!(style, EntryStyle::FromOutsideStock { .. }));
        }
        options.leads.at_run_ends = true;
        match &self.leads {
            Ends::None => None,
            Ends::Auto(radius) => {
                options.leads.cutting = true;
                let choices = vec![LeadStyle::SurfaceRoll { radius: *radius }, LeadStyle::None];
                options.leads.inbound = choices.clone();
                options.leads.outbound = choices;
                None
            }
            Ends::Custom(leads) => {
                options.leads.cutting = true;
                Some(leads.offer(options, |_| None))
            }
        }
    }
}
