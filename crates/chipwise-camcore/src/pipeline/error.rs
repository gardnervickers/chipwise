//! Planning failure diagnostics.

use std::fmt;

use chipwise_contact::{Contact, ContactError, ToolPose};
use chipwise_geom::Point3;
use chipwise_stockview::{Component, proof::Reason};
use chipwise_toolpath::OpId;

use super::PoseHit;
use crate::axis::AccessRefusal;

/// The stage that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stage {
    /// Chart mapping or lift.
    Chart,
    /// Pass generation.
    Pattern,
    /// Desired tool-axis selection.
    AxisPolicy,
    /// Reachable-axis projection.
    Admissibility,
    /// Cutter contact.
    Contact,
    /// Assembly and cutter clearance.
    Clearance,
    /// Axis smoothing and re-resolution.
    Smoothing,
    /// Optional fitting of checked cutting curves.
    Fitting,
    /// Entry, exit and inter-pass motion.
    Linking,
    /// Canonical toolpath validation.
    Validation,
}

/// Stable classification of a planning error.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum PlanErrorKind {
    /// The operation or one of its inputs is invalid.
    InvalidInput,
    /// The strategy cannot honor its contract on this chart.
    UnsupportedChart,
    /// The policy cannot evaluate this pass or disagrees with a solved axis.
    AxisPolicyConflict,
    /// Incoming material still occupies a thread mill's required pilot.
    ThreadPilotMissing,
    /// The cutter pitch cannot produce the selected thread.
    ThreadPitchMismatch {
        /// Catalog cutter pitch in millimetres per revolution.
        tool_pitch_mm: f64,
        /// Feature thread pitch in millimetres per revolution.
        thread_pitch_mm: f64,
    },
    /// The requested region has no usable motion.
    RegionEmpty,
    /// The cutter does not fit any part of the selected geometry: every
    /// offset, band or level it would cut collapsed at its size.
    CutterTooLarge,
    /// The pattern made motion, but resolution removed all of it: no piece
    /// could be certified clear of the part, fixtures or stock.
    MotionRemoved,
    /// Keep-outs cover all stock this roughing operation would cut.
    RoughingKeepOutsCoverStock,
    /// The cutter cannot reach the picked roughing floor within its allowances.
    PickedRoughingFloorUnreachable,
    /// No incoming stock in the selected removal region within the planning tolerance.
    NoMaterialRemaining,
    /// Cutting a hole from the incoming stock surface exceeds flute length.
    InsufficientFluteLength,
    /// Required tolerance could not be met.
    ToleranceNotAchievable,
    /// Holding tabs could not be placed on the contour.
    HoldingTabPlacement,
    /// The requested planar stock section exceeds the sampling budget.
    StockSectionLimit,
    /// The operation was cancelled.
    Cancelled,
    /// The requested orientation cannot be reached.
    UnreachableOrientation {
        /// Angular distance to the nearest reachable axis, in radians.
        error_rad: f64,
    },
    /// Accessibility search left no traversable cutting piece.
    AccessiblePath(Box<AccessRefusal>),
    /// A pose or sweep did not meet or could not certify clearance.
    CollisionUnresolved,
    /// The cutter would gouge the retained part on an axial hole cycle.
    HolePartCollision,
    /// A fixture witness blocked an axial hole cycle.
    HoleFixtureCollision {
        /// Scene obstacle name.
        fixture: String,
        /// Contact witness on the fixture in the part frame.
        contact_at: Point3,
        /// The tip's station along the full plunge at the witnessed pose.
        fraction: f64,
        /// Programmed end of the plunge, used to advise on depth.
        bottom: Point3,
        /// Axial withdrawal that would place the entire assembly above this fixture.
        lift_mm: Option<f64>,
    },
    /// No allowed entry could be certified for the start of this cut.
    NoAdmissibleEntry,
    /// Incoming stock exceeds the operation's finishing limits.
    ExcessFinishStock,
    /// The finishing stock check could not establish clearance or excess.
    FinishStockUnresolved,
    /// The underlying contact query failed.
    Contact(Box<ContactError>),
    /// Canonical toolpath validation failed.
    Validation,
    /// The first canonical error returned by the stock command validator.
    /// Keep its exact location and code for checked lowering.
    StockValidation(Box<chipwise_toolpath::ValidationError>),
}

impl PlanErrorKind {
    /// A failed finishing stock check, whether it proved excess or could not resolve it.
    pub fn is_finish_stock_refusal(&self) -> bool {
        matches!(self, Self::ExcessFinishStock | Self::FinishStockUnresolved)
    }
}

/// The dimension of a finishing stock limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FinishStockLimit {
    /// Axial stock depth above the programmed floor.
    Depth,
    /// Radial penetration of stock into the cutter's flank.
    Width,
    /// Straight-side width with the same sampled contact arc. A shallow
    /// crescent or several separate contacts can span a large angle.
    EquivalentWidth {
        /// Sum of occupied angular intervals on the leading flank.
        contact_rad: f64,
        /// Contact threshold for this ring, including the finishing tolerance
        /// and the slotting threshold on a bull-nose corner.
        checked_angle_rad: f64,
        /// Axial height of the sampled ring above the cutter tip.
        sample_height_mm: f64,
    },
}

impl FinishStockLimit {
    /// The dimension as used in diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Depth => "depth",
            Self::Width => "width",
            Self::EquivalentWidth { .. } => "equivalentWidth",
        }
    }
}

/// Evidence for a failed entry search. Different candidates can fail for different reasons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EntryBlock {
    /// A candidate could meet remaining stock beyond a machining limit.
    Boundary,
    /// The tool cannot be lifted out of the end of the previous piece.
    Withdrawal {
        /// Extra stock margin required above the flutes, in millimetres.
        clearance_mm: f64,
    },
    /// The start did not clear the shank and holder stock check.
    Holder,
}

impl EntryBlock {
    /// Explanation shared by general linking and finishing advice.
    pub fn explanation(self) -> &'static str {
        match self {
            Self::Boundary => {
                "An approach could not be verified clear of remaining stock outside the selected boundary. Clear an entry opening first or choose a cutting approach that stays inside the boundary."
            }
            Self::Holder => {
                "Could not verify shank or holder clearance at the start of the pass. Check flute length for shank clearance and stickout for holder clearance."
            }
            Self::Withdrawal { .. } => {
                "Could not verify clearance above the flutes while lifting out of the previous pass. Try longer flutes or rough the wall first."
            }
        }
    }
}

/// What the checker measured or was unable to clear at a finishing limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FinishStockEvidence {
    /// Which limit was checked.
    pub dimension: FinishStockLimit,
    /// Configured limit in millimetres, before tolerance.
    pub configured_limit_mm: f64,
    /// Effective limit in millimetres after tolerance.
    pub checked_limit_mm: f64,
    /// Observed depth or width in millimetres, possibly a lower bound.
    /// Absent when excess could not be proved.
    pub observed_mm: Option<f64>,
    /// Height of the stock at the witness, if known separately from its width.
    pub stock_above_tip_mm: Option<f64>,
}

/// One rejected link candidate in the part frame. This is evidence for
/// inspection only. It does not represent motion in the linked toolpath.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryAttempt {
    /// Pose checked by the linker, axis pointing from tip to spindle.
    pub pose: ToolPose,
    /// Directed endpoints of a rejected straight approach. Absent when
    /// only a station was checked or no such motion was attempted.
    pub descent: Option<[Point3; 2]>,
    /// Which check failed for this particular candidate. A failed stock
    /// clearance proof alone does not establish physical contact.
    pub obstacle: Option<crate::link::LeadObstacle>,
    /// A witnessed gouge on the retained part, when available. Assembly
    /// contacts carry their own obstacle witness on the parent error.
    pub gouge_at: Option<Point3>,
    /// The actual assembly supplied to the clearance checker.
    pub assembly: chipwise_cutter::Assembly,
}

/// A continuous stock check distinguishes overlap from an inability to
/// prove separation. Neither result is a distance measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StockMotionFailure {
    /// A point strictly inside both the incoming stock and this component.
    Contact {
        /// Assembly band carrying the witness.
        component: Component,
        /// Part coordinates, in mm.
        point: Point3,
    },
    /// The requested separation could not be established.
    Unresolved {
        /// Absent if evaluating the stock or the whole path failed first.
        component: Option<Component>,
        /// The uncertainty or exhausted allowance that stopped the check.
        reason: Reason,
    },
}

impl fmt::Display for StockMotionFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn band(component: Component) -> &'static str {
            match component {
                Component::Cutter => "Cutter",
                Component::Shank => "Shank",
                Component::Holder => "Holder or spindle nose",
            }
        }

        fn unresolved(reason: Reason) -> &'static str {
            match reason {
                Reason::History => "The incoming stock history is incomplete.",
                Reason::Unsupported => "The stock or motion model cannot bound this movement.",
                Reason::Boundary => "The path is too close to the possible stock boundary.",
                Reason::Contact => "Earlier contact with stock cannot be ruled out.",
                Reason::Numeric => "The geometry exceeds the numeric range of the stock check.",
                Reason::Precision => {
                    "The remaining separation is below the precision of the stock check."
                }
                Reason::Work => "The stock check reached its work limit.",
                Reason::Memory => "The stock check reached its memory limit.",
            }
        }

        match *self {
            Self::Contact { component, .. } => {
                write!(f, "{} overlaps incoming stock.", band(component))
            }
            Self::Unresolved { component, reason } => write!(
                f,
                "{} clearance from incoming stock is unresolved. {}",
                component.map(band).unwrap_or("Tool assembly"),
                unresolved(reason)
            ),
        }
    }
}

/// Evidence for a link refusal. The broader error kind controls which
/// geometric retries the linker can attempt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LinkRefusal {
    /// An ordered stock check of cutting or non-cutting movement failed.
    StockMotion {
        /// Zero-based span and item when a particular path leg failed.
        leg: Option<(usize, usize)>,
        /// Failure on the incoming stock at this step.
        failure: StockMotionFailure,
    },
    /// A cutting piece was not certified clear of incoming stock above the flutes.
    CutStockClearance,
    /// No admissible approach was found. Stock height is a measurement
    /// along the tool axis when available, in mm.
    Entry {
        /// Specific clearance check that prevented the entry, when known.
        block: Option<EntryBlock>,
        /// Measured stock height above the tip along the tool axis, in mm.
        stock_above_tip_mm: Option<f64>,
    },
    /// Compensation could not be started on a checked straight move.
    WearLeadIn,
    /// Compensation could not be cancelled on a checked straight move.
    WearLeadOut,
    /// A link, lead or exit would enter a zone set to be kept clear.
    AvoidZone,
    /// No final retract lifts the tool clear at the end of the last piece.
    FinalRetract,
}

/// Names, within [plan_code::SCOPE], of the [PlanError::finding] codes a
/// host decides on. Rewording a message never changes them.
pub mod plan_code {
    /// The scope of every planner finding.
    pub const SCOPE: &str = "plan";
    /// No entry reaches the piece, for a reason the linker could not name.
    pub const ENTRY_BLOCKED: &str = "entry_blocked";
    /// The shank or holder could not be cleared at the start of the piece.
    pub const ENTRY_HOLDER: &str = "entry_holder";
    /// The tool cannot be lifted out of the end of the previous piece.
    pub const ENTRY_WITHDRAWAL: &str = "entry_withdrawal";
    /// A stock clearance or non-cutting assembly check failed.
    pub const STOCK_CLEARANCE: &str = "stock_clearance";
    /// The motion would enter a zone set to be kept clear.
    pub const AVOID_ZONE: &str = "avoid_zone";
    /// No final retract lifts the tool clear.
    pub const FINAL_RETRACT: &str = "final_retract";
}

/// An operation failure with the stage, part-frame location and a readable reason.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanError {
    /// Operation that owns the failed work.
    pub op: OpId,
    /// Stage that detected the failure.
    pub stage: Stage,
    /// Part-frame location in mm, where available.
    pub location: Option<Point3>,
    /// Stable reason for programmatic handling.
    pub kind: PlanErrorKind,
    /// Finishing limit and measurements involved in a stock refusal.
    pub finish_stock: Option<FinishStockEvidence>,
    /// Specific link failure, independent of the explanation.
    pub link_refusal: Option<LinkRefusal>,
    /// Actual candidate geometry, if the linker could identify it.
    pub entry_attempt: Option<Box<EntryAttempt>>,
    /// Contact that proves an assembly clearance violation at this pose.
    pub assembly_contact: Option<Box<Contact>>,
    /// Machine body or travel finding that blocked this pose or chord.
    pub pose_hit: Option<Box<PoseHit>>,
    /// Explanation suitable for a machinist.
    pub message: String,
    /// Every piece `skip_unlinkable` left out, when it left out all of
    /// them; this error is the first. Empty otherwise.
    pub left_out: Box<[PlanError]>,
    /// Rejected piece or band for inspection only. Unlike `left_out`, this
    /// does not make an otherwise fatal refusal skippable.
    pub omitted: Option<Box<super::OmittedCut>>,
    /// Resolution's proof that the operation had nothing to cut: every
    /// sample of every generated pass was measured outside the selection,
    /// counted here by the limit that excluded it, and nothing else split,
    /// dropped or blocked any of its motion. `None` whenever any motion was
    /// removed for another reason or a value it was judged on was missing.
    pub outside_selection: Option<super::SelectionTrim>,
}

impl PlanError {
    /// A stock boundary that exhausted its construction budget. A contact
    /// solver iteration limit has different retry semantics.
    pub fn boundary_budget(&self) -> Option<chipwise_geom::BoundaryBudget> {
        let PlanErrorKind::Contact(error) = &self.kind else {
            return None;
        };
        match error.as_ref() {
            ContactError::BoundaryBudget { budget, .. } => Some(*budget),
            _ => None,
        }
    }

    /// The failure at its original part-frame witness. The host supplies
    /// the setup and decides whether an omitted operation is a warning.
    pub fn finding(&self) -> chipwise_finding::Finding {
        use super::PoseHitKind;
        use PlanErrorKind as K;
        use chipwise_contact::ObstacleKind;
        use chipwise_cutter::ComponentKind;
        use chipwise_finding::{At, Body, Class, Code, Finding, Frame, Severity, ToolPart};
        let (name, class) = match &self.kind {
            _ if self.link_refusal == Some(LinkRefusal::WearLeadIn) => {
                ("wear_lead_in", Class::Unreachable)
            }
            _ if self.link_refusal == Some(LinkRefusal::WearLeadOut) => {
                ("wear_lead_out", Class::Unreachable)
            }
            K::InvalidInput => ("invalid_input", Class::Unsupported),
            K::AxisPolicyConflict => ("axis_policy_conflict", Class::Unsupported),
            K::UnsupportedChart => ("unsupported_chart", Class::Unsupported),
            K::ThreadPilotMissing => ("thread_pilot_missing", Class::Unsupported),
            K::ThreadPitchMismatch { .. } => ("thread_pitch_mismatch", Class::Unsupported),
            K::RegionEmpty => ("empty_region", Class::Skipped),
            K::CutterTooLarge => ("cutter_too_large", Class::Unreachable),
            K::MotionRemoved => ("motion_removed", Class::Skipped),
            K::RoughingKeepOutsCoverStock => ("roughing_keep_outs_cover_stock", Class::Skipped),
            K::PickedRoughingFloorUnreachable => {
                ("picked_roughing_floor_unreachable", Class::Skipped)
            }
            K::NoMaterialRemaining => ("no_material", Class::Skipped),
            K::InsufficientFluteLength => ("flute_length", Class::Unreachable),
            K::ToleranceNotAchievable => ("tolerance", Class::Inconclusive),
            K::HoldingTabPlacement => ("tab_placement", Class::Unsupported),
            K::StockSectionLimit => ("stock_section_limit", Class::Inconclusive),
            K::Cancelled => ("cancelled", Class::Inconclusive),
            K::UnreachableOrientation { .. } => ("unreachable", Class::Unreachable),
            K::AccessiblePath(_) => ("accessible_path", Class::Unreachable),
            K::CollisionUnresolved => match self.pose_hit.as_deref() {
                Some(hit) if hit.kind == PoseHitKind::Travel => {
                    ("machine_travel", Class::Unreachable)
                }
                Some(hit) if hit.unresolved => ("machine_clearance", Class::Inconclusive),
                Some(_) => ("machine_collision", Class::Collision),
                None if self.assembly_contact.is_some() => ("assembly_contact", Class::Collision),
                None => match self.link_refusal {
                    Some(LinkRefusal::StockMotion {
                        failure: StockMotionFailure::Contact { .. },
                        ..
                    }) => (plan_code::STOCK_CLEARANCE, Class::Collision),
                    Some(LinkRefusal::CutStockClearance | LinkRefusal::StockMotion { .. }) => {
                        (plan_code::STOCK_CLEARANCE, Class::Inconclusive)
                    }
                    Some(LinkRefusal::AvoidZone) => (plan_code::AVOID_ZONE, Class::Inconclusive),
                    Some(LinkRefusal::FinalRetract) => {
                        (plan_code::FINAL_RETRACT, Class::Inconclusive)
                    }
                    _ => ("clearance", Class::Inconclusive),
                },
            },
            K::HolePartCollision => ("hole_part_collision", Class::Gouge),
            K::HoleFixtureCollision { .. } => ("hole_fixture_collision", Class::Collision),
            K::NoAdmissibleEntry => {
                let code = match self.link_refusal {
                    Some(LinkRefusal::Entry {
                        block: Some(EntryBlock::Holder),
                        ..
                    }) => plan_code::ENTRY_HOLDER,
                    Some(LinkRefusal::Entry {
                        block: Some(EntryBlock::Withdrawal { .. }),
                        ..
                    }) => plan_code::ENTRY_WITHDRAWAL,
                    _ => plan_code::ENTRY_BLOCKED,
                };
                (code, Class::Unreachable)
            }
            K::ExcessFinishStock => ("finish_stock", Class::Excess),
            K::Contact(_) => {
                let code = match self.boundary_budget() {
                    Some(chipwise_geom::BoundaryBudget::LatticePoints { .. }) => {
                        "stock_boundary_lattice_points"
                    }
                    Some(chipwise_geom::BoundaryBudget::Triangles { .. }) => {
                        "stock_boundary_triangles"
                    }
                    Some(_) => "stock_boundary_budget",
                    None => "contact_query",
                };
                (code, Class::Inconclusive)
            }
            K::FinishStockUnresolved => ("finish_stock_unresolved", Class::Inconclusive),
            K::Validation | K::StockValidation(_) => ("validation", Class::Unsupported),
        };
        let mut finding =
            Finding::new(Code::scoped(plan_code::SCOPE, name), class, Severity::Error);
        finding.op = Some(self.op.0.clone());
        finding.detail = Some(self.message.clone());
        if let Some(budget) = self.boundary_budget() {
            finding.limit = Some(budget.limit() as f64);
        }
        if let Some(LinkRefusal::Entry {
            block,
            stock_above_tip_mm,
        }) = self.link_refusal
        {
            finding.observed = stock_above_tip_mm;
            if let Some(EntryBlock::Withdrawal { clearance_mm }) = block {
                finding.limit = Some(clearance_mm);
            }
        }
        finding.at = self.location.map(|point| At {
            frame: Frame::Part,
            xyz: point.to_array(),
        });
        if let K::HoleFixtureCollision { fraction, .. } = self.kind {
            finding.move_fraction = chipwise_finding::MoveFraction::new(fraction);
            finding.cycle_stroke = Some(chipwise_finding::CycleStroke {
                phase: chipwise_finding::CyclePhase::Plunge,
                visit: None,
            });
        }
        if self.link_refusal == Some(LinkRefusal::CutStockClearance) {
            finding.body = Some(Body::Stock);
        }
        if let Some(LinkRefusal::StockMotion { leg, failure }) = self.link_refusal {
            finding.source = leg.and_then(|(span, item)| {
                Some(chipwise_finding::Span {
                    span: span.try_into().ok()?,
                    index: item.try_into().ok()?,
                })
            });
            finding.body = Some(Body::Stock);
            let component = match failure {
                StockMotionFailure::Contact { component, point } => {
                    finding.at = Some(At {
                        frame: Frame::Part,
                        xyz: point.to_array(),
                    });
                    Some(component)
                }
                StockMotionFailure::Unresolved { component, .. } => component,
            };
            finding.tool_part = component.map(|part| match part {
                Component::Cutter => ToolPart::Cutter,
                Component::Shank => ToolPart::Shank,
                Component::Holder => ToolPart::Holder,
            });
        }
        if let Some(stock) = self.finish_stock {
            finding.body = Some(Body::Stock);
            finding.observed = stock.observed_mm;
            // The finding describes the programmed limit. The setup diagnostic
            // also names the effective threshold that allowed for tolerance.
            finding.limit = Some(stock.configured_limit_mm);
        }
        if let Some(hit) = self.pose_hit.as_deref() {
            finding.machine_part = Some(hit.first.clone());
            if hit.kind == PoseHitKind::Body {
                finding.body = Some(match hit.second.as_str() {
                    "target" => Body::Part,
                    "in-process stock" => Body::Stock,
                    _ => Body::Machine(hit.second.clone()),
                });
            }
        } else if let Some(hit) = self.assembly_contact.as_deref() {
            finding.body = Some(match hit.obstacle_kind {
                ObstacleKind::Part => Body::Part,
                ObstacleKind::Stock => Body::Stock,
                ObstacleKind::Fixture => Body::Fixture(hit.obstacle_name.clone()),
                ObstacleKind::Machine => Body::Machine(hit.obstacle_name.clone()),
            });
            finding.tool_part = match hit.tool_component {
                ComponentKind::Cutter => Some(ToolPart::Cutter),
                ComponentKind::Neck | ComponentKind::Shank => Some(ToolPart::Shank),
                ComponentKind::Holder => Some(ToolPart::Holder),
                ComponentKind::SpindleNose => {
                    finding.machine_part = Some("spindle_nose".into());
                    None
                }
            };
            finding.observed = Some(hit.distance);
            finding.limit = hit.required_clearance_mm();
        } else if let K::HoleFixtureCollision {
            fixture,
            contact_at,
            ..
        } = &self.kind
        {
            finding.body = Some(Body::Fixture(fixture.clone()));
            finding.at.get_or_insert(At {
                frame: Frame::Part,
                xyz: contact_at.to_array(),
            });
        }
        finding
    }

    /// Build an error in the context of an operation.
    pub fn new(
        op: &OpId,
        stage: Stage,
        location: Option<Point3>,
        kind: PlanErrorKind,
        message: impl Into<String>,
    ) -> Self {
        // Prefer the caller's tool position. A lazy boundary query may
        // only have a query centre when the caller has no location.
        let location = location.or_else(|| match &kind {
            PlanErrorKind::Contact(error) => match error.as_ref() {
                ContactError::BoundaryBudget { location, .. } => *location,
                _ => None,
            },
            _ => None,
        });
        Self {
            op: op.clone(),
            stage,
            location,
            kind,
            finish_stock: None,
            link_refusal: None,
            assembly_contact: None,
            entry_attempt: None,
            pose_hit: None,
            message: message.into(),
            left_out: Box::default(),
            omitted: None,
            outside_selection: None,
        }
    }

    /// A pose or chord the machine cannot make, with the provider's finding.
    pub fn machine(op: &OpId, stage: Stage, hit: PoseHit) -> Self {
        let mut error = Self::new(
            op,
            stage,
            Some(hit.location),
            PlanErrorKind::CollisionUnresolved,
            format!("The machine cannot make this move: {hit}."),
        );
        error.pose_hit = Some(Box::new(hit));
        error
    }

    pub(super) fn contact(
        op: &OpId,
        stage: Stage,
        fallback: Option<Point3>,
        error: ContactError,
    ) -> Self {
        if let ContactError::Stopped { location } = error {
            return Self::new(
                op,
                stage,
                Some(location),
                PlanErrorKind::Cancelled,
                "Planning was cancelled.",
            );
        }
        let location = match &error {
            ContactError::NonFinite { location, .. }
            | ContactError::InvalidPushDirection { location, .. } => *location,
            ContactError::ZeroDirection { location, .. }
            | ContactError::InvalidInterval { location, .. }
            | ContactError::InvalidGrid { location, .. }
            | ContactError::InvalidGuide { location, .. }
            | ContactError::Unsupported { location, .. }
            | ContactError::StartInCollision { location, .. }
            | ContactError::Precision { location, .. }
            | ContactError::WorkLimit { location, .. }
            | ContactError::Clearance { location, .. } => Some(*location),
            _ => None,
        };
        let message = error.to_string();
        Self::new(
            op,
            stage,
            location.or(fallback),
            PlanErrorKind::Contact(Box::new(error)),
            message,
        )
    }
}

/// A point as messages print it: `[x, y, z]` in millimetres to 0.01 mm,
/// without trailing zeros, as the rest of the product rounds positions.
pub fn point_text(xyz: [f64; 3]) -> String {
    let [x, y, z] = xyz.map(|value| (value * 100.0).round() / 100.0 + 0.0);
    format!("[{x}, {y}, {z}]")
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({:?})", self.op.0, self.stage)?;
        if let Some(location) = self.location {
            write!(f, " at {} mm", point_text(location.to_array()))?;
        }
        write!(f, " — {}", self.message)
    }
}

impl std::error::Error for PlanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            PlanErrorKind::Contact(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planning_identity_depends_on_the_witness_and_condition_not_wording() {
        use chipwise_finding::{Body, Class, Frame};
        let mut error = PlanError::machine(
            &OpId("finish".into()),
            Stage::Clearance,
            PoseHit {
                kind: super::super::PoseHitKind::Body,
                first: "nose".into(),
                second: "lug".into(),
                location: Point3::new(2., 3., 4.),
                unresolved: false,
            },
        );
        let hit = error.finding();
        assert_eq!(hit.class, Class::Collision);
        assert_eq!(hit.at.unwrap().frame, Frame::Part);
        assert_eq!(hit.body, Some(Body::Machine("lug".into())));
        assert_eq!(hit.op.as_deref(), Some("finish"));
        error.message = "Updated presentation".into();
        assert_eq!(hit.id(), error.finding().id());
        error.pose_hit.as_mut().unwrap().unresolved = true;
        assert_eq!(error.finding().class, Class::Inconclusive);
        assert_ne!(hit.id(), error.finding().id());
    }

    /// A refusal names its place to 0.01 mm, not as raw floats.
    #[test]
    fn a_plan_error_rounds_its_place() {
        let error = PlanError::new(
            &OpId("op-3".into()),
            Stage::Linking,
            Some(Point3::new(-35.0001, 14.936423572036354, 38.9)),
            PlanErrorKind::NoAdmissibleEntry,
            "No admissible entry",
        );
        assert_eq!(
            error.to_string(),
            "op-3 (Linking) at [-35, 14.94, 38.9] mm — No admissible entry"
        );
        assert_eq!(point_text([-0.001, 0.0, 2.5]), "[0, 0, 2.5]");
    }
}
