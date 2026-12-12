//! Local, fixed-RPM advice. No look-ahead or edits to the source motion.
use chipwise_feeds::{CommandStatus, FeedsError, ProfileSnapshot, ToolProfile, physics::*};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Policy {
    pub limits: Limits,
    /// Without a ceiling, only suggest reductions. Increases additionally
    /// require an explicit peak chip ceiling.
    pub feed_cap_mm_min: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Reading {
    pub coverage: &'static str,
    pub status: &'static str,
    pub reason: Option<String>,
    pub advance_per_tooth_mm: Option<f64>,
    pub loads: Option<Loads>,
    pub controlling: Option<LimitId>,
    pub margins: Vec<Margin>,
    pub suggested_feed_mm_min: Option<f64>,
    pub suggested_limit: Option<LimitId>,
}

impl Reading {
    fn utilization(&self, id: LimitId) -> Option<f64> {
        let margin = self.margins.iter().find(|m| m.id == id)?;
        Some(margin.actual? / margin.bound)
    }

    /// Fraction of available spindle power at the commanded speed.
    pub fn power_utilization(&self) -> Option<f64> {
        self.utilization(LimitId::PowerKw)
    }

    /// Fraction of available shaft torque at the commanded speed.
    pub fn torque_utilization(&self) -> Option<f64> {
        self.utilization(LimitId::TorqueNm)
    }

    /// The larger of power and torque fractions. One denotes full capacity.
    pub fn spindle_utilization(&self) -> Option<f64> {
        Some(self.power_utilization()?.max(self.torque_utilization()?))
    }
}

pub struct Calculator {
    pub(crate) drill: bool,
    pub(crate) tool: ToolProfile,
    pub(crate) machine: String,
    pub(crate) material: String,
    pub(crate) spindle_range: Option<String>,
    pub(crate) model: PreparedCut,
    policy: Policy,
    monotone: bool,
}

impl Calculator {
    pub fn new(
        profiles: &ProfileSnapshot,
        range: Option<&str>,
        policy: Policy,
    ) -> Result<Self, FeedsError> {
        Self::prepare(profiles, range, policy, PreparedCut::new(profiles, range)?)
    }

    /// Use the actual sampled cutter profile for all loads. The profile
    /// snapshot still supplies nominal tool, material and machine properties.
    pub fn from_profile(
        profiles: &ProfileSnapshot,
        range: Option<&str>,
        policy: Policy,
    ) -> Result<Self, FeedsError> {
        Self::prepare(
            profiles,
            range,
            policy,
            PreparedCut::from_profile(profiles, range)?,
        )
    }

    fn prepare(
        profiles: &ProfileSnapshot,
        range: Option<&str>,
        mut policy: Policy,
        model: PreparedCut,
    ) -> Result<Self, FeedsError> {
        policy
            .limits
            .max_deflection_mm
            .get_or_insert(profiles.tool.max_deflection_mm);
        if let Some(cap) = policy.feed_cap_mm_min {
            if !cap.is_finite() || cap <= 0.0 || policy.limits.max_chip_mm.is_none() {
                return Err(FeedsError::new(
                    "feed cap requires a positive finite value and --max-chip",
                ));
            }
        }
        // Validate supplied limits even if a replay has no supported cuts.
        model
            .evaluate(
                Motion {
                    rpm: profiles.machine.min_rpm,
                    center_mm_min: 1.0,
                },
                Contact::Air,
            )?
            .assess(&policy.limits)?;
        Ok(Self {
            drill: profiles.family.geometry == "drill",
            tool: profiles.tool.clone(),
            machine: profiles.machine.name.clone(),
            material: profiles.material.name.clone(),
            spindle_range: range.map(String::from).or_else(|| {
                profiles
                    .machine
                    .speed_ranges
                    .first()
                    .map(|r| r.name.clone())
            }),
            model,
            policy,
            monotone: profiles.material.chip_thickness_exponent <= 1.0,
        })
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    pub fn evaluate(&self, motion: Motion, contact: Contact<'_>) -> Result<Reading, FeedsError> {
        self.read(motion, contact, true)
    }

    pub(crate) fn read(
        &self,
        motion: Motion,
        contact: Contact<'_>,
        suggest_feeds: bool,
    ) -> Result<Reading, FeedsError> {
        let station = self.model.station(contact)?;
        let p = station.evaluate(motion)?;
        let assessment = p.assess(&self.policy.limits)?;
        let mut result = Reading {
            coverage: match p.coverage {
                Coverage::Air => "air",
                Coverage::Resolved => "resolved",
                Coverage::Unsupported => "unsupported",
                Coverage::Unresolved => "unresolved",
            },
            status: match assessment.status {
                CommandStatus::WithinLimits => "within_limits",
                CommandStatus::ExceedsLimits => "exceeds_limits",
                CommandStatus::Unmodeled => "unmodeled",
            },
            reason: None,
            advance_per_tooth_mm: Some(p.advance_per_tooth_mm),
            loads: p.loads,
            controlling: assessment.controlling().map(|m| m.id),
            margins: assessment.margins,
            suggested_feed_mm_min: None,
            suggested_limit: None,
        };
        // The feed-search argument below covers only lateral milling.
        if !suggest_feeds
            || p.coverage != Coverage::Resolved
            || matches!(contact, Contact::Surface { .. })
            || matches!(
                self.model.edge(),
                MillingEdge::Drill { .. } | MillingEdge::Profile
            )
        {
            return Ok(result);
        }
        if motion.rpm < p.capacity.min_rpm || motion.rpm > p.capacity.max_rpm {
            result.reason = Some("RPM outside selected range".into());
        } else if !self.monotone {
            result.reason = Some("Feed search requires chip exponent at most one".into());
        } else {
            let cap = self
                .policy
                .feed_cap_mm_min
                .unwrap_or(motion.center_mm_min)
                .min(p.capacity.max_feed_mm_min);
            let mut upper = self.policy.limits;
            upper.min_chip_mm = None;
            // At fixed RPM and contact, peak chip scales with feed. Power,
            // force and beam loads scale as F or F^(1-exponent) between
            // the energy-law breakpoints. Only upper bounds are monotone.
            let fits = |feed| -> Result<bool, FeedsError> {
                let candidate = station.evaluate(Motion {
                    center_mm_min: feed,
                    ..motion
                })?;
                Ok(candidate.assess(&upper)?.status == CommandStatus::WithinLimits)
            };
            let mut lo = 0.0;
            let mut hi = cap;
            if fits(cap)? {
                lo = cap;
            } else {
                for _ in 0..64 {
                    let mid = lo + (hi - lo) / 2.0;
                    if mid == lo || mid == hi {
                        break;
                    }
                    if fits(mid)? {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
            }
            if lo > 0.0 {
                let check = station
                    .evaluate(Motion {
                        center_mm_min: lo,
                        ..motion
                    })?
                    .assess(&self.policy.limits)?;
                if check.status == CommandStatus::WithinLimits {
                    result.suggested_feed_mm_min = Some(lo);
                    result.suggested_limit = check.controlling().map(|m| m.id);
                }
            }
            if result.suggested_feed_mm_min.is_none() {
                result.reason =
                    Some("No rate found within the feed ceiling and process limits".into());
            }
        }
        Ok(result)
    }
}
