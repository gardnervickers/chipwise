use super::{FeedsError, positive};
use chipwise_feeds::{
    CalculationOptions, CoolantMode, CutPoint, CutResult, EngagementRequest, ExplainRequest,
    Explanation, IntentOutcome, IntentRequest, LimitKind, MachineProfile, ProfileSnapshot,
    ProfiledOptions, Range, RecommendationRequest, ToolProfile, calculate_profiled_with_coolant,
    calculate_with_intent,
    calculator::{builtin_material, builtin_strategy, builtin_tool_family},
    deflection_limited_engagement, evaluate_cut, explain_cut,
    path_feed::{PlanarFeedInput, PlanarFeedReference, Side, planar_circular_feed},
};
use chipwise_toolpath::{Feed, MoveKind};
use chipwise_tools::ToolKind;
use std::f64::consts::{PI, TAU};

const POWER_FRACTION: f64 = 0.85;

/// A machining operation and any geometry required by its calculator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OperationClass {
    /// Face an open surface.
    Facing,
    /// Open a passage at full cutter width.
    FullWidthRoughing,
    /// Constant-engagement clearing.
    AdaptiveRoughing,
    /// Constant-engagement clearing with a pocket entry.
    AdaptivePocket,
    /// Conventional pocket or slot with a full-width opening pass.
    PocketOrSlot,
    /// Internal circular milling.
    Bore {
        /// Target bore diameter in mm.
        diameter_mm: f64,
        /// Radial stock to leave in mm.
        radial_allowance_mm: f64,
        /// Boundary allowance in mm.
        boundary_tolerance_mm: f64,
    },
    /// Finish a wall or outside profile.
    Contour,
    /// Finish a floor with a flat or bullnose cutter.
    FloorFinish,
    /// Freeform finishing by parallel, waterline, or scallop passes.
    SurfaceFinish,
    /// Cut a chamfer using the tool's included angle.
    Chamfer {
        /// Radial chamfer width in mm.
        width_mm: f64,
    },
    /// Drill at full diameter with the supplied axial depth.
    Drilling,
    /// Mill threads.
    ThreadMilling {
        /// Major thread diameter in mm.
        major_diameter_mm: f64,
        /// Thread pitch in mm.
        pitch_mm: f64,
        /// True for an internal thread.
        internal: bool,
    },
    /// Rigid tap at the supplied pitch.
    Tapping {
        /// Thread pitch in mm.
        pitch_mm: f64,
        /// Pilot diameter in mm, if known.
        tap_drill_mm: Option<f64>,
    },
}

impl OperationClass {
    /// Calculator cutting profile and strategy. Tapping uses its specialized solver.
    pub fn profiles(self) -> Option<(&'static str, &'static str)> {
        let (_, profile, strategy) = self.calculator_names();
        (!matches!(self, Self::Tapping { .. })).then_some((profile, strategy))
    }

    fn calculator_names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Facing => ("facing", "facing", "facing"),
            Self::FullWidthRoughing => ("roughing", "slotting", "slotting"),
            Self::AdaptiveRoughing => ("roughing", "roughing", "adaptive_roughing"),
            Self::AdaptivePocket => ("adaptive_pocket", "roughing", "adaptive_roughing"),
            Self::PocketOrSlot => ("pocket", "slotting", "slotting"),
            Self::Bore { .. } => ("bore", "boring", "slotting"),
            Self::Contour => ("contour", "wall_finishing", "profile_finishing"),
            Self::FloorFinish => ("flat", "floor_finishing", "pocket_finishing"),
            Self::SurfaceFinish => ("parallel", "surface_finishing", "profile_finishing"),
            Self::Chamfer { .. } => ("chamfer", "chamfering", "profile_finishing"),
            Self::Drilling => ("drilling", "drilling", "standard"),
            Self::ThreadMilling { .. } => ("thread_mill", "thread_milling", "profile_finishing"),
            Self::Tapping { .. } => ("tapping", "tapping", "standard"),
        }
    }
}

/// Radial engagement for a milling cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RadialEngagement {
    /// Straight-wall width of cut in mm.
    WidthMm(f64),
    /// Total symmetric slot-entry angle in radians, up to one full revolution.
    /// A straight-wall immersion angle from stockview uses a different convention.
    MaxAngleRad(f64),
}

impl RadialEngagement {
    fn width(self, diameter: f64) -> Result<f64, FeedsError> {
        let width = match self {
            Self::WidthMm(width) => width,
            Self::MaxAngleRad(angle) => {
                positive(angle, "Engagement angle must be positive and finite")?;
                if angle > TAU {
                    return Err(FeedsError::InvalidInput(
                        "Engagement angle exceeds one revolution",
                    ));
                }
                diameter * (1.0 - (angle / 2.0).cos()) / 2.0
            }
        };
        positive(width, "Radial engagement must be positive and finite")?;
        if width > diameter {
            return Err(FeedsError::InvalidInput(
                "Radial engagement exceeds cutter diameter",
            ));
        }
        Ok(width)
    }
}

/// Optional strategy geometry and search restrictions established before calculation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EngagementBounds {
    /// Depth available from stock, or axial stock allowance for a finishing pass.
    pub depth_mm: Option<f64>,
    /// Limit on the axial step for full-width roughing.
    pub axial_step_limit_mm: Option<f64>,
    /// Maximum search width for an adaptive cut.
    pub radial_cap_mm: Option<f64>,
    /// Known radial stock for contour, adaptive, or surface finish.
    pub fixed_radial: Option<RadialEngagement>,
    /// Hold the contour to its full axial depth.
    pub full_depth_finish: bool,
    /// Allow an exterior entry to open at a shallow depth.
    pub exterior_entry: bool,
    /// Authored axial step. Hold this depth, bounded by available stock.
    pub authored_stepdown_mm: Option<f64>,
    /// Authored radial step. Hold this width.
    pub authored_stepover_mm: Option<f64>,
}

/// How much engagement the operation supplies to the calculator.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum EngagementInput {
    /// Use the operation's default calculator search bounds.
    #[default]
    CalculatorDefault,
    /// Search using known geometry and optional restrictions.
    Search(EngagementBounds),
    /// Calculate for a specified axial depth and radial width.
    Fixed {
        /// Axial stock engagement in mm.
        doc_mm: f64,
        /// Radial stock engagement.
        radial: RadialEngagement,
    },
}

/// Source category of declared face mill insert limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacingLimitBasis {
    /// Published by the manufacturer.
    Manufacturer,
    /// Supplied by the planner or user.
    UserAssumption,
}

/// Declared insert limits for the facing calculator.
#[derive(Clone, Debug, PartialEq)]
pub struct FacingLimits {
    /// Permitted chipload range in mm.
    pub chipload_mm: Range,
    /// Maximum axial depth of cut in mm.
    pub max_axial_doc_mm: f64,
    /// Description of the applicable cutting data.
    pub source: String,
    /// Origin of the declaration.
    pub basis: FacingLimitBasis,
}

/// Material, machine, tool, and engagement for one operation.
pub struct OperationInput<'a> {
    /// Operation class.
    pub class: OperationClass,
    /// Known engagement or strategy search parameters.
    pub engagement: EngagementInput,
    /// Bundled material catalog key.
    pub material: &'a str,
    /// Rated calculator machine profile.
    pub machine: &'a MachineProfile,
    /// Coolant delivered at this operation.
    pub coolant: CoolantMode,
    /// Normalized calculator tool, with its mapped family.
    pub tool: &'a ToolProfile,
}

/// Resolve a catalog cutter kind and flute count as the STEP CAM adapter does.
pub fn calculator_family(kind: ToolKind, flutes: Option<u32>) -> Result<&'static str, FeedsError> {
    Ok(match kind {
        ToolKind::FlatEndmill | ToolKind::SingleFluteEndmill if flutes == Some(1) => {
            "single_flute_endmill"
        }
        ToolKind::FlatEndmill
        | ToolKind::SingleFluteEndmill
        | ToolKind::ThreadMill
        | ToolKind::BarrelEndmill => "flat_endmill",
        ToolKind::BallEndmill => "ball_endmill",
        ToolKind::BullnoseEndmill => "bullnose_endmill",
        ToolKind::Drill | ToolKind::Tap => "drill",
        ToolKind::SpotDrill => "spot_drill",
        ToolKind::FaceMill => "face_mill",
        ToolKind::ChamferMill => "chamfer_mill",
        _ => return Err(FeedsError::UnknownToolFamily(kind.label().into())),
    })
}

/// Calculator readouts for the programmed cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutReadouts {
    /// Effective chipload (thread pitch for tapping) in mm.
    pub chipload_mm: f64,
    /// Effective surface speed in m/min.
    pub surface_speed_m_min: f64,
    /// Material removal rate in cm³/min, when modeled.
    pub mrr_cm3_min: Option<f64>,
    /// Spindle power in kW.
    pub power_kw: f64,
    /// Share of rated spindle power, in percent.
    pub power_percent: f64,
    /// Modeled spindle torque in N·m.
    pub torque_nm: f64,
    /// Available spindle torque in N·m, when modeled.
    pub available_torque_nm: Option<f64>,
}

impl CutReadouts {
    fn milling(cut: &CutResult, machine: &MachineProfile) -> Self {
        Self {
            chipload_mm: cut.chipload_mm,
            surface_speed_m_min: cut.surface_speed_m_min,
            mrr_cm3_min: Some(cut.mrr_cm3_min),
            power_kw: cut.power_kw,
            power_percent: 100.0 * cut.power_kw / machine.spindle_power_kw,
            torque_nm: cut.torque_nm,
            available_torque_nm: Some(cut.available_torque_nm),
        }
    }
}

/// Speeds and feeds for one operation, with the calculator's diagnostics.
#[derive(Clone, Debug)]
pub struct OperationFeeds {
    /// Programmed spindle speed in rev/min.
    pub spindle_rpm: f64,
    /// Programmed cutting tip feed in mm/min, including any bore center conversion.
    pub cutting_feed_mm_min: f64,
    /// Calculator depth in mm for milling and drilling.
    pub doc_mm: Option<f64>,
    /// Calculator width in mm for milling and drilling.
    pub woc_mm: Option<f64>,
    /// Recommended radial pass spacing in mm.
    pub stepover_mm: Option<f64>,
    /// Required radial passes for thread milling.
    pub thread_radial_passes: Option<usize>,
    /// Nominal cutting readouts.
    pub readouts: CutReadouts,
    /// Model constraints limiting the recommendation.
    pub limiting_constraints: Vec<String>,
    /// Model explanations and provenance.
    pub explanations: Vec<Explanation>,
    /// Warnings and calculator notes, in evaluation order.
    pub warnings: Vec<String>,
    pub(crate) model: Option<CutModel>,
    entry_feed_mm_min: f64,
    pitch_mm: Option<f64>,
}

#[derive(Clone, Debug)]
pub(crate) struct CutModel {
    pub(crate) request: RecommendationRequest,
    pub(crate) result: CutResult,
    pub(crate) conversion: f64,
}

impl OperationFeeds {
    /// Nominal feed for a canonical move kind. Clearance links should be marked Rapid.
    pub fn feed(&self, kind: MoveKind) -> Feed {
        if kind == MoveKind::Rapid {
            return Feed::Rapid;
        }
        if kind.is_cutting()
            && let Some(pitch) = self.pitch_mm
        {
            return Feed::PerRevolution(pitch);
        }
        Feed::PerMinute(match kind {
            MoveKind::Plunge | MoveKind::Ramp => self.entry_feed_mm_min,
            _ => self.cutting_feed_mm_min,
        })
    }

    /// Nominal feed converted to mm/min at the operation RPM, or None for rapid.
    pub fn programmed_mm_min(&self, kind: MoveKind) -> Option<f64> {
        match self.feed(kind) {
            Feed::Rapid => None,
            Feed::PerMinute(feed) => Some(feed),
            Feed::PerRevolution(feed) => Some(feed * self.spindle_rpm),
        }
    }

    /// Re-evaluate milling or drilling loads at fixed geometry, spindle and tip feed.
    /// Specialized thread and tap solvers have no equivalent steady cut.
    pub fn readouts_at(
        &self,
        doc_mm: f64,
        radial: RadialEngagement,
        rpm: f64,
        feed_mm_min: f64,
    ) -> Result<CutReadouts, FeedsError> {
        let model = self.model.as_ref().ok_or(FeedsError::InvalidInput(
            "Fixed-feed readouts require milling or drilling",
        ))?;
        positive(doc_mm, "Axial engagement must be positive and finite")?;
        positive(rpm, "Spindle RPM must be positive and finite")?;
        positive(feed_mm_min, "Programmed feed must be positive and finite")?;
        let width = radial.width(model.request.profiles.tool.diameter_mm)?;
        let feed = feed_mm_min / model.conversion;
        if doc_mm == model.result.doc_mm
            && width == model.result.woc_mm
            && rpm == model.result.rpm
            && feed == model.result.feed_mm_min
        {
            return Ok(CutReadouts::milling(
                &model.result,
                &model.request.profiles.machine,
            ));
        }
        let mut point = CutPoint {
            doc_mm,
            woc_mm: width,
            chipload_mm: model.result.chipload_mm,
            surface_speed_m_min: model.result.surface_speed_m_min,
        };
        let reference = evaluate_cut(&model.request, &point);
        positive(
            reference.feed_mm_min,
            "Fixed-feed reference has no modeled feed",
        )?;
        point.surface_speed_m_min = reference.effective_diameter_mm * PI * rpm / 1000.0;
        point.chipload_mm *= (feed / reference.feed_mm_min) * (reference.rpm / rpm);
        positive(
            point.chipload_mm,
            "Fixed-feed chipload is not representable",
        )?;
        positive(
            point.surface_speed_m_min,
            "Fixed-feed surface speed is not representable",
        )?;
        let result = evaluate_cut(&model.request, &point);
        Ok(CutReadouts::milling(
            &result,
            &model.request.profiles.machine,
        ))
    }
}

/// Calculate nominal feeds with the STEP CAM operation's cutting policy.
pub fn calculate_operation(input: &OperationInput<'_>) -> Result<OperationFeeds, FeedsError> {
    calculate(input, None)
}

/// Calculate nominal feeds for a facing tool with declared insert limits.
pub fn calculate_operation_with_facing_limits(
    input: &OperationInput<'_>,
    limits: &FacingLimits,
) -> Result<OperationFeeds, FeedsError> {
    if input.class != OperationClass::Facing {
        return Err(FeedsError::InvalidInput(
            "Insert limits require a facing operation",
        ));
    }
    limits.chipload_mm.validate_positive("insert chipload")?;
    positive(
        limits.max_axial_doc_mm,
        "Maximum insert depth must be positive and finite",
    )?;
    calculate(input, Some(limits))
}

fn calculate(
    input: &OperationInput<'_>,
    inserts: Option<&FacingLimits>,
) -> Result<OperationFeeds, FeedsError> {
    let mut material = builtin_material(input.material)
        .ok_or_else(|| FeedsError::UnknownMaterial(input.material.into()))?;
    let family = builtin_tool_family(&input.tool.family)
        .ok_or_else(|| FeedsError::UnknownToolFamily(input.tool.family.clone()))?;
    let (_, _, strategy) = input.class.calculator_names();
    let strategy = builtin_strategy(strategy)
        .ok_or(FeedsError::InvalidInput("Calculator strategy unavailable"))?;
    let mut tool = input.tool.clone();
    tool.ballnose = family.ballnose;
    if input.material == "titanium"
        && tool.tool_material == "carbide"
        && !matches!(
            input.class,
            OperationClass::Drilling | OperationClass::Tapping { .. }
        )
        && let Some(carbide) = material.tooling.get_mut("carbide")
    {
        carbide.surface_speed_m_min = Range {
            minimum: 45.0,
            maximum: 66.5,
        };
        let scale = (0.6 + 0.4 * (tool.diameter_mm / 12.0).sqrt()).clamp(0.7, 1.2);
        carbide.chipload_ratio = carbide.chipload_ratio.scaled(scale);
    }
    let snapshot = ProfileSnapshot {
        machine: input.machine.clone(),
        material,
        tool,
        family,
        strategy: Some(strategy),
        provenance: Default::default(),
    };
    snapshot.validate()?;
    let engagement = ResolvedEngagement::new(input.engagement, snapshot.tool.diameter_mm)?;
    let mut feeds = match input.class {
        OperationClass::Tapping {
            pitch_mm,
            tap_drill_mm,
        } => holes::tapping(&snapshot, pitch_mm, tap_drill_mm, input.coolant)?,
        OperationClass::ThreadMilling {
            major_diameter_mm,
            pitch_mm,
            internal,
        } => holes::thread_milling(
            &snapshot,
            major_diameter_mm,
            pitch_mm,
            internal,
            input.coolant,
        )?,
        _ => milling(&snapshot, input.class, engagement, input.coolant, inserts)?,
    };
    positive(
        feeds.cutting_feed_mm_min,
        "Cutting feed must be positive and finite",
    )?;
    positive(
        feeds.entry_feed_mm_min,
        "Entry feed must be positive and finite",
    )?;
    positive(feeds.spindle_rpm, "Spindle RPM must be positive and finite")?;
    if input.material == "titanium" {
        feeds.explanations.push(Explanation {
            field: "rpm".into(),
            value: feeds.spindle_rpm,
            unit: "rpm".into(),
            limited_by: LimitKind::MaterialSpeed,
            text: "Spindle speed calculated for material Ti-6Al-4V with the selected cutter, coolant and machine limits.".into(),
            source: "Chipwise CAM material defaults".into(),
        });
    }
    Ok(feeds)
}

mod holes;

#[derive(Clone, Copy)]
struct ResolvedEngagement {
    bounds: EngagementBounds,
    fixed: Option<(f64, f64)>,
    width: Option<f64>,
}

impl ResolvedEngagement {
    fn new(input: EngagementInput, diameter: f64) -> Result<Self, FeedsError> {
        let (bounds, fixed) = match input {
            EngagementInput::CalculatorDefault => (EngagementBounds::default(), None),
            EngagementInput::Search(bounds) => (bounds, None),
            EngagementInput::Fixed { doc_mm, radial } => {
                positive(doc_mm, "Axial engagement must be positive and finite")?;
                (
                    EngagementBounds::default(),
                    Some((doc_mm, radial.width(diameter)?)),
                )
            }
        };
        for value in [
            bounds.depth_mm,
            bounds.axial_step_limit_mm,
            bounds.radial_cap_mm,
            bounds.authored_stepdown_mm,
            bounds.authored_stepover_mm,
        ]
        .into_iter()
        .flatten()
        {
            positive(value, "Engagement bounds must be positive and finite")?;
        }
        if let Some(width) = bounds.authored_stepover_mm {
            RadialEngagement::WidthMm(width).width(diameter)?;
        }
        let width = bounds
            .fixed_radial
            .map(|radial| radial.width(diameter))
            .transpose()?;
        Ok(Self {
            bounds,
            fixed,
            width,
        })
    }
}

fn reserve_power(machine: &mut MachineProfile) {
    machine.power_scale = machine.power_scale.min(POWER_FRACTION);
    for range in &mut machine.speed_ranges {
        if let Some(power) = &mut range.spindle_power_kw {
            *power = power.min(machine.spindle_power_kw);
        }
    }
}

fn power_explanation(power_kw: f64) -> Explanation {
    Explanation {
        field: "power_kw".into(),
        value: power_kw,
        unit: "kW".into(),
        limited_by: LimitKind::SpindlePower,
        text: "This cut is limited by machine power. The planner reserves at least 15% of rated spindle power.".into(),
        source: "Chipwise CAM spindle budget".into(),
    }
}

struct Recommendation {
    result: CutResult,
    request: RecommendationRequest,
    notes: Vec<String>,
    explanations: Vec<Explanation>,
}

fn resolve(outcome: IntentOutcome) -> Result<Recommendation, FeedsError> {
    let calculation = outcome.outcome;
    let result = calculation
        .result
        .filter(|result| result.valid)
        .ok_or_else(|| {
            chipwise_feeds::FeedsError::no_valid_cut(
                calculation
                    .error
                    .unwrap_or_else(|| "No feasible recommendation".into()),
                calculation.best_attempt,
            )
        })?;
    let mut notes = calculation.warnings;
    for note in calculation
        .defaults
        .into_values()
        .filter_map(|resolution| resolution.note)
    {
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    if !result.limiting_constraints.is_empty() {
        notes.push(format!(
            "Calculator limits: {}",
            result.limiting_constraints.join(", ")
        ));
    }
    notes.extend(outcome.notes.into_iter().map(|note| note.text));
    Ok(Recommendation {
        result,
        request: calculation.request,
        notes,
        explanations: outcome.explanations,
    })
}

fn budgeted_cut(
    profiles: &ProfileSnapshot,
    coolant: CoolantMode,
    can_reduce_width: bool,
    recommend: impl Fn(
        &ProfileSnapshot,
        Option<f64>,
    ) -> Result<IntentOutcome, chipwise_feeds::FeedsError>,
) -> Result<Recommendation, FeedsError> {
    let mut outcome = recommend(profiles, None)?;
    let Some(normal) = outcome.outcome.result.as_ref().filter(|cut| cut.valid) else {
        return resolve(outcome);
    };
    reserve_power(&mut outcome.outcome.request.profiles.machine);
    let request = &outcome.outcome.request;
    let mut point = CutPoint {
        doc_mm: normal.doc_mm,
        woc_mm: normal.woc_mm,
        chipload_mm: normal.chipload_mm,
        surface_speed_m_min: normal.surface_speed_m_min,
    };
    let nominal = evaluate_cut(request, &point);
    let exceeds = nominal.rpm <= 0.0
        || ["power_max", "torque_max", "rpm_range_gap", "thrust_max"]
            .iter()
            .any(|key| {
                nominal
                    .violations
                    .get(*key)
                    .is_some_and(|excess| *excess > 1e-7)
            });
    if !exceeds {
        return resolve(outcome);
    }

    point.chipload_mm = request.constraints.chipload_mm.minimum;
    let minimum = evaluate_cut(request, &point);
    if minimum.valid {
        // Preserve RPM and engagement while searching down to the chipload floor.
        let mut accepted = minimum;
        let mut upper = normal.chipload_mm;
        for _ in 0..32 {
            point.chipload_mm = (accepted.chipload_mm + upper) / 2.0;
            let evaluated = evaluate_cut(request, &point);
            if evaluated.valid {
                accepted = evaluated;
            } else {
                upper = point.chipload_mm;
            }
        }
        let options = CalculationOptions {
            doc_mm: request.constraints.doc_mm,
            woc_mm: request.constraints.woc_mm,
            ..Default::default()
        };
        outcome.outcome.result = Some(accepted);
        outcome
            .explanations
            .retain(|item| item.limited_by == LimitKind::Coolant);
        outcome.explanations.extend(explain_cut(&ExplainRequest {
            outcome: Some(outcome.outcome.clone()),
            result: None,
            profiles: profiles.clone(),
            options,
            intent: None,
            coolant: Some(coolant),
        })?);
    } else {
        let mut limited = profiles.clone();
        reserve_power(&mut limited.machine);
        let same_depth = can_reduce_width.then(|| recommend(&limited, Some(normal.doc_mm)));
        outcome = match same_depth {
            Some(Ok(cut))
                if cut
                    .outcome
                    .result
                    .as_ref()
                    .is_some_and(|result| result.valid) =>
            {
                cut
            }
            _ => recommend(&limited, None)?,
        };
    }
    let mut recommendation = resolve(outcome)?;
    let explanation = power_explanation(recommendation.result.power_kw);
    recommendation.notes.push(explanation.text.clone());
    recommendation.explanations.push(explanation);
    Ok(recommendation)
}

fn milling(
    snapshot: &ProfileSnapshot,
    class: OperationClass,
    engagement: ResolvedEngagement,
    coolant: CoolantMode,
    inserts: Option<&FacingLimits>,
) -> Result<OperationFeeds, FeedsError> {
    let tool = &snapshot.tool;
    let diameter = tool.diameter_mm;
    let reach = tool
        .flute_length_mm
        .unwrap_or(tool.stickout_mm)
        .min(tool.stickout_mm);
    let bounds = engagement.bounds;
    let depth = bounds.depth_mm.unwrap_or(reach);
    let (operation, profile, _) = class.calculator_names();
    let intent = IntentRequest {
        coolant,
        ..Default::default()
    };

    if class == OperationClass::Drilling {
        let doc = engagement
            .fixed
            .map(|(doc, _)| doc)
            .or(bounds.depth_mm)
            .ok_or(FeedsError::InvalidInput("Drilling requires an axial depth"))?;
        if engagement
            .fixed
            .map(|(_, width)| width)
            .or(engagement.width)
            .is_some_and(|width| width != diameter)
        {
            return Err(FeedsError::InvalidInput(
                "Drilling requires full-diameter engagement",
            ));
        }
        let options = CalculationOptions {
            doc_mm: Range::fixed(doc),
            woc_mm: Range::fixed(diameter),
            restarts: 8,
            ..Default::default()
        };
        let recommendation = budgeted_cut(snapshot, coolant, false, |profiles, _| {
            calculate_with_intent(profiles, &options, intent)
        })?;
        return Ok(summarize(recommendation, diameter, 1.0));
    }

    let adaptive = matches!(
        class,
        OperationClass::AdaptiveRoughing | OperationClass::AdaptivePocket
    );
    let full_width = class == OperationClass::FullWidthRoughing;
    let long = (adaptive || full_width) && tool.stickout_mm > 4.0 * diameter;
    let (max_doc, fixed_doc, max_woc, fixed_woc) = match class {
        OperationClass::Facing => (
            bounds
                .depth_mm
                .unwrap_or(0.5)
                .min(reach)
                .min(diameter * 0.2),
            None,
            Some(diameter * 0.5),
            None,
        ),
        OperationClass::FullWidthRoughing => (
            depth
                .min(reach)
                .min(diameter * 0.35)
                .min(bounds.axial_step_limit_mm.unwrap_or(f64::INFINITY)),
            None,
            None,
            None,
        ),
        OperationClass::AdaptiveRoughing | OperationClass::AdaptivePocket => (
            depth.min(reach).min(diameter * 1.75),
            None,
            Some(bounds.radial_cap_mm.unwrap_or(diameter * 0.22)),
            engagement.width,
        ),
        OperationClass::PocketOrSlot => (depth.min(reach).min(diameter * 0.25), None, None, None),
        OperationClass::Bore { .. } => (depth.min(reach).min(diameter * 0.12), None, None, None),
        OperationClass::Contour => (
            depth.min(reach),
            bounds.full_depth_finish.then_some(depth),
            None,
            Some(engagement.width.unwrap_or(0.3).min(diameter)),
        ),
        OperationClass::FloorFinish => {
            let allowance = bounds.depth_mm.unwrap_or(0.2);
            let overlap =
                (diameter - 2.0 * tool.corner_radius_mm.unwrap_or(0.0)).min(diameter * 0.99);
            (
                allowance,
                Some(allowance),
                Some(overlap),
                Some((diameter * 0.6).min(overlap)),
            )
        }
        OperationClass::SurfaceFinish => {
            let allowance = bounds.depth_mm.unwrap_or(0.2);
            (
                allowance,
                Some(allowance),
                Some(diameter * 0.12),
                engagement.width,
            )
        }
        OperationClass::Chamfer { width_mm } => {
            let angle = tool.included_angle_deg.ok_or(FeedsError::InvalidInput(
                "Chamfer calculation requires the tool's included angle",
            ))?;
            let width = RadialEngagement::WidthMm(width_mm).width(diameter)?;
            let doc = width / (angle.to_radians() / 2.0).tan();
            (doc, Some(doc), Some(width), Some(width))
        }
        _ => return Err(FeedsError::InvalidInput("Expected a milling operation")),
    };
    let authored_doc = bounds.authored_stepdown_mm;
    let fixed_doc = authored_doc.map(|doc| doc.min(depth)).or(fixed_doc);
    let min_doc_mm = if bounds.exterior_entry && fixed_doc.is_none() {
        Some(max_doc.min(diameter * 0.025))
    } else {
        (adaptive && !long && fixed_doc.is_none()).then_some(max_doc.min(diameter * 1.5))
    };
    let mut options = ProfiledOptions {
        operation: operation.into(),
        cutting_profile: profile.into(),
        cut_load_percent: 100.0,
        min_doc_mm,
        max_doc_mm: Some(max_doc.max(authored_doc.unwrap_or(0.0))),
        max_woc_mm: max_woc,
        fixed_doc_mm: fixed_doc,
        fixed_woc_mm: bounds.authored_stepover_mm.or(fixed_woc),
        surface_speed: (snapshot.family.name == "face_mill")
            .then(|| tool.material_overrides.get(&snapshot.material.name))
            .flatten()
            .and_then(|limits| limits.surface_speed_m_min),
        radial_chip_thinning: (!chipwise_feeds::plastic_finish_profile(
            &snapshot.material.name,
            profile,
        ))
        .then_some(adaptive),
        max_deflection_mm: long.then_some(tool.max_deflection_mm),
        restarts: 8,
        ..Default::default()
    };
    if let Some((doc, width)) = engagement.fixed {
        options.min_doc_mm = None;
        options.max_doc_mm = Some(doc);
        options.max_woc_mm = Some(width);
        options.fixed_doc_mm = Some(doc);
        options.fixed_woc_mm = Some(width);
    }
    if let Some(limits) = inserts {
        options.set_insert_limits(
            limits.chipload_mm,
            limits.max_axial_doc_mm,
            &limits.source,
            match limits.basis {
                FacingLimitBasis::Manufacturer => "manufacturer",
                FacingLimitBasis::UserAssumption => "user_assumption",
            },
        );
    }
    let can_reduce_width =
        adaptive && options.fixed_doc_mm.is_none() && options.fixed_woc_mm.is_none();
    let mut recommendation = budgeted_cut(
        snapshot,
        coolant,
        can_reduce_width,
        |profiles, preserve_doc| {
            let mut options = options.clone();
            if let Some(doc) = preserve_doc {
                options.fixed_doc_mm = Some(doc);
                options.min_doc_mm = None;
            }
            let mut cut = calculate_profiled_with_coolant(profiles, &options, coolant);
            if adaptive
                && options.min_doc_mm.is_some()
                && !cut.as_ref().is_ok_and(|cut| {
                    cut.outcome
                        .result
                        .as_ref()
                        .is_some_and(|result| result.valid)
                })
            {
                options.min_doc_mm = None;
                cut = calculate_profiled_with_coolant(profiles, &options, coolant);
            }
            cut
        },
    )?;

    let cut = &recommendation.result;
    let mut stepover = if full_width
        || matches!(
            class,
            OperationClass::Bore { .. } | OperationClass::PocketOrSlot
        ) {
        cut.woc_mm.min(diameter / 2.0)
    } else {
        cut.woc_mm
    };
    if long {
        let engagement = deflection_limited_engagement(&EngagementRequest {
            request: recommendation.request.clone(),
            doc_mm: cut.doc_mm,
            surface_speed_m_min: cut.surface_speed_m_min,
            chipload_mm: cut.chipload_mm,
            max_deflection_mm: tool.max_deflection_mm,
            max_woc_mm: options.max_woc_mm.or(Some(diameter)),
        })?;
        stepover = stepover.min(engagement.max_woc_mm);
        recommendation.explanations.extend(engagement.explanations);
    }
    if full_width {
        recommendation.notes.push(
            "Roughing feed models full-width engagement when the first pass opens material.".into(),
        );
    }
    let mut conversion = 1.0;
    if let OperationClass::Bore {
        diameter_mm,
        radial_allowance_mm,
        boundary_tolerance_mm,
    } = class
    {
        for allowance in [radial_allowance_mm, boundary_tolerance_mm] {
            if !allowance.is_finite() || allowance < 0.0 {
                return Err(FeedsError::InvalidInput(
                    "Bore allowances must be finite and nonnegative",
                ));
            }
        }
        let target = diameter_mm - 2.0 * radial_allowance_mm - boundary_tolerance_mm;
        positive(
            target,
            "Bore diameter after allowances must be positive and finite",
        )?;
        let feed = planar_circular_feed(&PlanarFeedInput {
            feed_mm_min: cut.feed_mm_min,
            input_reference: PlanarFeedReference::Contour,
            contour_diameter_mm: target.min(diameter + 2.0 * stepover),
            cutter_diameter_mm: diameter,
            side: Side::Internal,
            max_feed_mm_min: snapshot.machine.max_feed_mm_min,
        })?;
        conversion = feed.tool_center_feed_mm_min / cut.feed_mm_min;
        recommendation.notes.push(format!(
            "The bore feed accounts for its smallest tool-center orbit ({:.3} mm diameter).",
            feed.tool_center_diameter_mm
        ));
    }
    Ok(summarize(recommendation, stepover, conversion))
}

fn summarize(recommendation: Recommendation, stepover: f64, conversion: f64) -> OperationFeeds {
    let Recommendation {
        result,
        request,
        mut notes,
        explanations,
    } = recommendation;
    for note in &result.warnings {
        if !notes.contains(note) {
            notes.push(note.clone());
        }
    }
    OperationFeeds {
        spindle_rpm: result.rpm,
        cutting_feed_mm_min: result.feed_mm_min * conversion,
        doc_mm: Some(result.doc_mm),
        woc_mm: Some(result.woc_mm),
        stepover_mm: Some(stepover),
        thread_radial_passes: None,
        readouts: CutReadouts::milling(&result, &request.profiles.machine),
        limiting_constraints: result.limiting_constraints.clone(),
        explanations,
        warnings: notes,
        entry_feed_mm_min: result.plunge_mm_min,
        pitch_mm: None,
        model: Some(CutModel {
            request,
            result,
            conversion,
        }),
    }
}
