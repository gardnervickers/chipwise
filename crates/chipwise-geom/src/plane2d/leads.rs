// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapted from vendored camlib src/profiles.rs (d05c0df) and
// src/contour/entry.rs (camlib-profile-entry.patch). See LICENSE.camlib.md.

use super::edges::clearance_within;
use super::{Contour2, OffsetSide, Plane2dError, Region2, Result, Seg2, check_tolerance};
use crate::{GeomError, Point2};
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Whether the lead approaches or departs from the join on the profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LeadEnd {
    /// The lead ends at the join, traversing toward the profile.
    In,
    /// The lead starts at the join, traversing away from the profile.
    Out,
}

/// The cuttable side of a closed boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LeadBoundarySide {
    /// The cutter is inside the ring, for example in a hole.
    Interior,
    /// The cutter is outside the ring, for example around a boss.
    Exterior,
}

impl LeadBoundarySide {
    /// Converts the cuttable side to left or right relative to ring traversal.
    ///
    /// For a spindle rotating clockwise as seen from the positive chart
    /// normal, climb traversal keeps retained material on the right. Travel
    /// clockwise around an exterior profile and counterclockwise around an
    /// interior profile. Reverse those directions for conventional milling
    /// or a counterclockwise spindle.
    pub fn facing(self, ring: &Contour2) -> Result<OffsetSide> {
        let area = ring.signed_area();
        if !ring.is_closed() || area == 0.0 {
            return Err(Plane2dError::Topology(
                "lead boundary needs a closed ring with nonzero area",
            ));
        }
        Ok(if (area > 0.0) == (self == Self::Interior) {
            OffsetSide::Left
        } else {
            OffsetSide::Right
        })
    }
}

/// Dimensions of a straight lead.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeadLine {
    /// Total length along the line, in millimetres.
    pub length_mm: f64,
    /// Angle away from the tangent continuation toward the cuttable side.
    /// Zero gives a tangent lead and π/2 gives a perpendicular lead.
    pub angle_radians: f64,
}

/// Candidate geometry to try at a profile join.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LeadRequest {
    /// Try a tangent arc, a smaller sweep at the same radius, then a line.
    Arc {
        /// Radius of both arc candidates, in millimetres.
        radius_mm: f64,
        /// Requested sweep in radians, strictly between zero and 2π.
        sweep_radians: f64,
        /// Alternate sweep in radians, strictly between zero and the requested sweep.
        shorter_sweep_radians: f64,
        /// Last candidate if neither arc fits.
        fallback_line: LeadLine,
    },
    /// Try just a straight lead.
    Line(LeadLine),
    /// Omit the lead.
    None,
}

/// One constraint on the whole tool-centre lead segment.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum LeadConstraint<'a> {
    /// Stay inside or on the boundary of this region.
    Inside(&'a Region2),
    /// Stay outside or on the boundary of this region.
    Outside(&'a Region2),
}

/// Candidate in the order requested by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LeadCandidate {
    /// Requested arc.
    Arc,
    /// Fallback arc with shorter sweep.
    ShorterArc,
    /// Requested or fallback line.
    Line,
}

/// Admitted lead geometry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeadGeometry {
    /// Directed segment, including the exact join with the profile.
    pub segment: Seg2,
    /// Candidate that supplied the segment.
    pub candidate: LeadCandidate,
}

/// Why a lead candidate did not fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LeadRejectionReason {
    /// The lead could not be represented as a resolved segment at this tolerance.
    BelowResolution,
    /// Some part of the lead violates a region constraint by more than tolerance.
    RegionConstraint {
        /// Index in the caller's constraint slice.
        index: usize,
    },
}

/// Rejected candidate and its first failed check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeadRejection {
    /// Candidate that was attempted.
    pub candidate: LeadCandidate,
    /// First failed check.
    pub reason: LeadRejectionReason,
}

/// Lead and any failures that preceded it, in attempt order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeadResult {
    /// First admitted candidate, if any.
    pub lead: Option<LeadGeometry>,
    /// Empty for a successful first candidate or a request to omit the lead.
    pub rejected: Vec<LeadRejection>,
}

/// Constructs and checks a lead at a fractional station on a directed segment.
///
/// At a corner, pass the outgoing profile segment for a lead-in and the
/// incoming segment for a lead-out. All constraints must hold along the
/// analytic lead, including its endpoints. `tolerance_mm` is the maximum
/// excursion across the represented constraints, apart from floating-point
/// roundoff. Prepare those regions for the tool centre in advance, including
/// any allowance or uncertainty margin required by the caller. Candidates
/// shorter than or equal to the tolerance are below resolution. An empty
/// constraint slice permits either side.
pub fn lead_at(
    edge: Seg2,
    fraction: f64,
    end: LeadEnd,
    side: OffsetSide,
    request: LeadRequest,
    constraints: &[LeadConstraint<'_>],
    tolerance_mm: f64,
) -> Result<LeadResult> {
    check_tolerance(tolerance_mm)?;
    check_range("lead join fraction", fraction, 0.0, 1.0)?;
    edge.validate(tolerance_mm.max(edge.roundoff()))?;
    let join = edge.point_at(fraction);
    let tangent = edge.tangent_at(fraction)?.get();
    let side_sign = if side == OffsetSide::Left { 1.0 } else { -1.0 };
    let along = if end == LeadEnd::Out { 1.0 } else { -1.0 } * tangent;
    let normal = side_sign * tangent.perp();
    let line = |line: LeadLine| {
        let (away, along_amount) = line.angle_radians.sin_cos();
        let other = join + line.length_mm * (along_amount * along + away * normal);
        directed_segment(join, other, end, None)
    };
    let arc = |radius: f64, sweep: f64| {
        let radial_change = 2.0 * (sweep * 0.5).sin().powi(2);
        let other = join + radius * (sweep.sin() * along + radial_change * normal);
        let center = join + radius * normal;
        let segment = directed_segment(join, other, end, Some((center, side == OffsetSide::Left)));
        // Rounding can put a nearly coincident endpoint on the wrong sweep branch.
        ((segment.sweep().abs() - sweep).abs() < PI).then_some(segment)
    };

    let candidates: &[_] = match request {
        LeadRequest::Arc {
            radius_mm,
            sweep_radians,
            shorter_sweep_radians,
            fallback_line,
        } => {
            check_range("lead radius", radius_mm, f64::MIN_POSITIVE, f64::MAX)?;
            check_range(
                "lead sweep",
                sweep_radians,
                f64::MIN_POSITIVE,
                TAU.next_down(),
            )?;
            check_range(
                "shorter lead sweep",
                shorter_sweep_radians,
                f64::MIN_POSITIVE,
                sweep_radians.next_down(),
            )?;
            validate_line(fallback_line)?;
            &[
                (LeadCandidate::Arc, arc(radius_mm, sweep_radians)),
                (
                    LeadCandidate::ShorterArc,
                    arc(radius_mm, shorter_sweep_radians),
                ),
                (LeadCandidate::Line, Some(line(fallback_line))),
            ]
        }
        LeadRequest::Line(request) => {
            validate_line(request)?;
            &[(LeadCandidate::Line, Some(line(request)))]
        }
        LeadRequest::None => &[],
    };

    let mut result = LeadResult {
        lead: None,
        rejected: Vec::new(),
    };
    for &(candidate, segment) in candidates {
        let Some(segment) = segment.filter(|&segment| is_resolved(segment, tolerance_mm)) else {
            result.rejected.push(LeadRejection {
                candidate,
                reason: LeadRejectionReason::BelowResolution,
            });
            continue;
        };
        match failing_constraint(segment, constraints, tolerance_mm)? {
            Some(index) => result.rejected.push(LeadRejection {
                candidate,
                reason: LeadRejectionReason::RegionConstraint { index },
            }),
            None => {
                result.lead = Some(LeadGeometry { segment, candidate });
                break;
            }
        }
    }
    Ok(result)
}

fn directed_segment(
    join: Point2,
    other: Point2,
    end: LeadEnd,
    arc: Option<(Point2, bool)>,
) -> Seg2 {
    let (from, to) = match end {
        LeadEnd::In => (other, join),
        LeadEnd::Out => (join, other),
    };
    match arc {
        Some((center, ccw)) => Seg2::Arc {
            from,
            to,
            center,
            ccw,
        },
        None => Seg2::Line { from, to },
    }
}

fn is_resolved(segment: Seg2, tolerance_mm: f64) -> bool {
    let roundoff = segment.roundoff();
    segment.from() != segment.to()
        && segment.length() > tolerance_mm.max(roundoff)
        && segment.validate(roundoff).is_ok()
}

fn failing_constraint(
    segment: Seg2,
    constraints: &[LeadConstraint<'_>],
    tolerance_mm: f64,
) -> Result<Option<usize>> {
    for (index, constraint) in constraints.iter().enumerate() {
        let valid = match constraint {
            LeadConstraint::Inside(region) => {
                clearance_within(region, segment, -tolerance_mm, f64::INFINITY)?
            }
            LeadConstraint::Outside(region) => {
                clearance_within(region, segment, f64::NEG_INFINITY, tolerance_mm)?
            }
        };
        if !valid {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

fn validate_line(line: LeadLine) -> Result<()> {
    check_range(
        "lead line length",
        line.length_mm,
        f64::MIN_POSITIVE,
        f64::MAX,
    )?;
    check_range("lead line angle", line.angle_radians, 0.0, FRAC_PI_2)
}

fn check_range(what: &'static str, value: f64, min: f64, max: f64) -> Result<()> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(GeomError::OutOfRange {
            what,
            value,
            min,
            max,
        }
        .into())
    }
}
