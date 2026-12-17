// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapted tab placement and depth profiles from camlib src/contour/tabs.rs
// and src/profiles.rs. See LICENSE.camlib.md.

use super::contour::{directed_angle, norm};
use super::{Contour2, Plane2dError, Result, Seg2, check_tolerance};
use crate::{GeomError, Point2};
use serde::{Deserialize, Serialize};

/// Specifies tab centers on a tool-center path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum TabPlacement {
    /// Place exactly this many tabs, adapting the spacing around corners.
    Count(usize),
    /// Target center-to-center spacing in millimetres. The nearest positive
    /// number of equally spaced sites is used before accounting for corners.
    Spacing(f64),
    /// Explicit arc lengths on the original contour in `[0, length]`.
    ArcLengths(Vec<f64>),
    /// Project chart positions to the tool-center path. Each position must be
    /// within half the tab width (or the tolerance if larger) of the path.
    Positions(Vec<Point2>),
}

/// Depth change at the ends of a tab.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum TabShape {
    /// Depth jumps at the ends of the plateau.
    Rectangle,
    /// Two ramps meet at the tab top. Width measures the base at the floor.
    Triangle,
    /// Linear ramps to and from the plateau.
    Trapezoid {
        /// Positive depth change per millimetre along the path. One gives
        /// the 45-degree ramps used in camlib.
        rise_per_mm: f64,
    },
}

/// Geometry and placement constraints for holding tabs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabOptions {
    /// Desired material width, at the top for rectangle and trapezoid or at
    /// the floor for triangle. The tool-center plateau adds the tool
    /// diameter to the material width at the top.
    pub width_mm: f64,
    /// Tab top height above the floor.
    pub height_mm: f64,
    /// The tool radius, used to keep the cutter off the tab top.
    pub tool_radius_mm: f64,
    /// Minimum distance along the path between a tab (including its
    /// longest ramp) and a non-tangent joint.
    pub corner_clearance_mm: f64,
    /// Minimum distance along the path between a tab (including its
    /// longest ramp) and either endpoint of an open contour or the seam of
    /// the returned closed contour.
    pub seam_clearance_mm: f64,
    /// How to place tab centers.
    pub placement: TabPlacement,
    /// The depth profile off the plateau.
    pub shape: TabShape,
}

/// A tab's constant-depth plateau on the planned tool-center path.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabInterval {
    /// Arc length of the start of the plateau.
    pub start_mm: f64,
    /// Arc length of the end of the plateau.
    pub end_mm: f64,
}

/// Holding-tab intervals on a tool-center contour.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TabPlan {
    contour: Contour2,
    seam_offset_mm: f64,
    intervals: Vec<TabInterval>,
    height_mm: f64,
    width_mm: f64,
    shape: TabShape,
    ramp_budget_mm: f64,
}

/// A sample of the piecewise-linear depth profile.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabDepthKnot {
    /// Arc length along the planned contour.
    pub along_mm: f64,
    /// Chart depth, with increasing values above the floor.
    pub depth_mm: f64,
}

/// A tab depth profile on the planned contour.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TabDepthProfile {
    knots: Vec<TabDepthKnot>,
}

impl TabPlan {
    /// Tool-center contour for these intervals. Explicit positions on a
    /// closed contour may have moved its seam into a clear gap.
    pub fn contour(&self) -> &Contour2 {
        &self.contour
    }

    /// Arc length on the input contour of the planned contour's start.
    pub fn seam_offset_mm(&self) -> f64 {
        self.seam_offset_mm
    }

    /// Plateau intervals in increasing order on the planned contour.
    pub fn intervals(&self) -> &[TabInterval] {
        &self.intervals
    }

    /// Distance along the path for the lift remaining at this cutting depth.
    pub fn ramp_length_mm(&self, lift_mm: f64) -> f64 {
        ramp_length(self.shape, lift_mm, self.width_mm, self.height_mm)
    }

    /// Computes the depth along the planned contour for a constant base
    /// depth. Tabs are inactive at or above their top.
    pub fn depth_profile(&self, floor_mm: f64, depth_mm: f64) -> Result<TabDepthProfile> {
        let top = floor_mm + self.height_mm;
        finite("tab top depth", top)?;
        finite("tab profile depth", depth_mm)?;
        if top <= floor_mm {
            return Err(Plane2dError::Resolution(
                "tab height is below chart depth resolution",
            ));
        }
        if depth_mm < floor_mm {
            return Err(GeomError::OutOfRange {
                what: "tab profile depth",
                value: depth_mm,
                min: floor_mm,
                max: f64::MAX,
            }
            .into());
        }

        let mut knots = vec![knot(0.0, depth_mm)];
        if depth_mm < top {
            let ramp = self.ramp_length_mm(top - depth_mm);
            if ramp > self.ramp_budget_mm {
                return Err(Plane2dError::Resolution(
                    "tab depth rounding exceeds its reserved ramp length",
                ));
            }
            for interval in &self.intervals {
                let start = interval.start_mm - ramp;
                let end = interval.end_mm + ramp;
                if self.shape != TabShape::Rectangle
                    && (start >= interval.start_mm || end <= interval.end_mm)
                {
                    return Err(Plane2dError::Resolution(
                        "tab ramp is below arc-length resolution",
                    ));
                }
                knots.extend([
                    knot(start, depth_mm),
                    knot(interval.start_mm, top),
                    knot(interval.end_mm, top),
                    knot(end, depth_mm),
                ]);
            }
        }
        knots.push(knot(self.contour.length(), depth_mm));
        if knots
            .windows(2)
            .any(|pair| pair[0].along_mm > pair[1].along_mm)
        {
            return Err(Plane2dError::Resolution(
                "tab-depth knots cannot be ordered at this resolution",
            ));
        }
        Ok(TabDepthProfile { knots })
    }
}

impl TabDepthProfile {
    /// Ordered profile knots, including both depths at rectangular tab
    /// edges. Adjacent knots at different arc lengths interpolate linearly.
    pub fn knots(&self) -> &[TabDepthKnot] {
        &self.knots
    }

    /// Right-hand depth at an arc length, clamped at both ends. NaN selects
    /// the first knot, as for contour point evaluation.
    pub fn depth_at(&self, along_mm: f64) -> f64 {
        let index = self.knots.partition_point(|k| k.along_mm <= along_mm);
        match index {
            0 => self.knots[0].depth_mm,
            end if end == self.knots.len() => self.knots[end - 1].depth_mm,
            _ => {
                let a = self.knots[index - 1];
                let b = self.knots[index];
                let fraction = (along_mm - a.along_mm) / (b.along_mm - a.along_mm);
                a.depth_mm + (b.depth_mm - a.depth_mm) * fraction
            }
        }
    }

    /// Unique interior arc lengths at which to split the planned contour.
    /// Pass these to [`Contour2::split_at`] to retain line and arc primitives.
    pub fn breakpoints_mm(&self) -> Vec<f64> {
        let mut cuts = Vec::new();
        for pair in self.knots.windows(2).skip(1) {
            if pair[0].along_mm < pair[1].along_mm {
                cuts.push(pair[0].along_mm);
            }
        }
        cuts
    }
}

/// Plans tabs on a tool-center contour. Placement reserves room for the
/// plateaus, maximum ramp lengths and requested clearances. Open contours
/// keep their endpoints. Closed contours account for clearance across the seam.
/// A joint is treated as a corner when the tangent mismatch times the
/// shorter adjacent segment length exceeds `tol` (or roundoff if larger).
pub fn plan_tabs(contour: &Contour2, options: &TabOptions, tol: f64) -> Result<TabPlan> {
    check_tolerance(tol)?;
    positive("tab width", options.width_mm)?;
    positive("tab height", options.height_mm)?;
    nonnegative("tool radius", options.tool_radius_mm)?;
    nonnegative("tab corner clearance", options.corner_clearance_mm)?;
    nonnegative("tab seam clearance", options.seam_clearance_mm)?;
    if let TabShape::Trapezoid { rise_per_mm } = options.shape {
        positive("tab ramp slope", rise_per_mm)?;
    }

    let tol = tol.max(contour.roundoff());
    let top_width = if options.shape == TabShape::Triangle {
        0.0
    } else {
        options.width_mm
    };
    let half = top_width / 2.0 + options.tool_radius_mm;
    let ramp = ramp_length(
        options.shape,
        options.height_mm,
        options.width_mm,
        options.height_mm,
    );
    let reserve = half + ramp + tol;
    let corner_reserve = reserve + options.corner_clearance_mm;
    let seam_reserve = reserve + options.seam_clearance_mm;
    let step = 2.0 * reserve;
    finite("tab clearance", corner_reserve.max(seam_reserve).max(step))?;
    let joints = segment_starts(contour)?;
    let length = contour.length();
    let corners = corner_positions(contour, &joints, tol)?;
    let automatic = |count| {
        let anchor = if contour.is_closed() {
            anchor(contour, &joints, tol)
        } else {
            None
        };
        automatic_centers(
            contour,
            count,
            step,
            seam_reserve,
            &corners,
            corner_reserve,
            anchor,
        )
    };
    let mut seam = 0.0;
    let mut centers = match &options.placement {
        TabPlacement::Count(count) => automatic(*count)?,
        TabPlacement::Spacing(spacing) => {
            positive("tab spacing", *spacing)?;
            let count = (length / spacing).round().max(1.0) as usize;
            automatic(count)?
        }
        placement => {
            let mut centers =
                explicit_centers(contour, placement, length, options.width_mm, &joints, tol)?;
            centers.sort_by(|a, b| a.along.total_cmp(&b.along));
            if contour.is_closed() {
                seam = explicit_seam(contour, &centers, step, seam_reserve, &joints, tol)?;
            } else {
                check_open_endpoints(contour, &centers, step, seam_reserve)?;
            }
            check_explicit_corners(contour, &centers, &corners, corner_reserve)?;
            centers.into_iter().map(|site| site.along).collect()
        }
    };

    let contour = if seam == 0.0 {
        contour.clone()
    } else {
        for center in &mut centers {
            *center = (*center - seam).rem_euclid(length);
        }
        centers.sort_by(f64::total_cmp);
        let pieces = contour.split_at(&[seam], tol)?;
        let before = &pieces[0];
        let after = &pieces[1];
        let segments = after
            .segments()
            .iter()
            .chain(before.segments())
            .copied()
            .collect();
        let approximation = before.approximation().max(after.approximation());
        Contour2::new(segments, true, tol)?.with_source_approximation(approximation)?
    };
    let intervals = centers
        .into_iter()
        .map(|center| TabInterval {
            start_mm: center - half,
            end_mm: center + half,
        })
        .collect::<Vec<_>>();
    if half > 0.0 && intervals.iter().any(|i| i.start_mm >= i.end_mm) {
        return Err(Plane2dError::Resolution(
            "tab plateau is below arc-length resolution",
        ));
    }
    Ok(TabPlan {
        contour,
        seam_offset_mm: seam,
        intervals,
        height_mm: options.height_mm,
        width_mm: options.width_mm,
        shape: options.shape,
        ramp_budget_mm: ramp + tol,
    })
}

/// Projects explicit chart positions first to a selected part boundary and
/// then to a matching tool-center contour. Supply the resulting arc lengths
/// as [`TabPlacement::ArcLengths`]. Distances are accepted up to the
/// respective limits plus `tol`.
pub fn tab_positions_on_path(
    boundary: &Contour2,
    path: &Contour2,
    positions: &[Point2],
    max_position_error_mm: f64,
    max_offset_mm: f64,
    tol: f64,
) -> Result<Vec<f64>> {
    check_tolerance(tol)?;
    nonnegative("tab position error limit", max_position_error_mm)?;
    nonnegative("tab offset distance limit", max_offset_mm)?;
    check_count(positions.len())?;
    let boundary_starts = segment_starts(boundary)?;
    let path_starts = segment_starts(path)?;
    let position_limit = max_position_error_mm + tol;
    let offset_limit = max_offset_mm + tol;
    finite("tab projection limit", position_limit.max(offset_limit))?;
    positions
        .iter()
        .enumerate()
        .map(|(index, &p)| {
            let site = |reason| tab_site(index + 1, Some(p), reason);
            let hit = project(boundary, &boundary_starts, p, position_limit).map_err(|error| {
                site(format!(
                    "Cannot locate the picked position on the part boundary ({error})."
                ))
            })?;
            let projected =
                project(path, &path_starts, hit.point, offset_limit).map_err(|error| {
                    site(format!(
                        "Cannot reach the picked position on the offset cutter path ({error})."
                    ))
                })?;
            Ok(projected.along)
        })
        .collect()
}

fn tab_site(number: usize, point: Option<Point2>, reason: String) -> Plane2dError {
    Plane2dError::TabSite {
        number,
        point: point.filter(|point| point.is_finite()),
        reason,
    }
}

fn knot(along_mm: f64, depth_mm: f64) -> TabDepthKnot {
    TabDepthKnot { along_mm, depth_mm }
}

fn ramp_length(shape: TabShape, rise: f64, width: f64, height: f64) -> f64 {
    match shape {
        TabShape::Rectangle => 0.0,
        TabShape::Triangle => (rise / height) * (width / 2.0),
        TabShape::Trapezoid { rise_per_mm } => rise / rise_per_mm,
    }
}

fn finite(what: &'static str, value: f64) -> Result<()> {
    if !value.is_finite() {
        return Err(GeomError::NonFinite { what }.into());
    }
    Ok(())
}

fn positive(what: &'static str, value: f64) -> Result<()> {
    nonnegative(what, value)?;
    if value == 0.0 {
        return Err(GeomError::Degenerate {
            what,
            value_mm: value,
        }
        .into());
    }
    Ok(())
}

fn nonnegative(what: &'static str, value: f64) -> Result<()> {
    if !value.is_finite() || value < 0.0 {
        return Err(GeomError::OutOfRange {
            what,
            value,
            min: 0.0,
            max: f64::MAX,
        }
        .into());
    }
    Ok(())
}

fn check_count(count: usize) -> Result<()> {
    if !(1..=1000).contains(&count) {
        return Err(GeomError::OutOfRange {
            what: "tab count",
            value: count as f64,
            min: 1.0,
            max: 1000.0,
        }
        .into());
    }
    Ok(())
}

fn segment_starts(contour: &Contour2) -> Result<Vec<f64>> {
    let mut starts = Vec::with_capacity(contour.segments().len());
    let mut sum = 0.0;
    for &segment in contour.segments() {
        starts.push(sum);
        sum += segment.length();
        if sum <= *starts.last().expect("one length was appended") {
            return Err(Plane2dError::Resolution(
                "segment length is below contour arc-length resolution",
            ));
        }
    }
    Ok(starts)
}

fn corner_positions(contour: &Contour2, joints: &[f64], tol: f64) -> Result<Vec<f64>> {
    let segments = contour.segments();
    let first_joint = usize::from(!contour.is_closed());
    let incoming = segments
        .iter()
        .cycle()
        .skip(segments.len() - 1 + first_joint);
    let mut corners = Vec::new();
    for ((&after, &before), &at) in segments[first_joint..]
        .iter()
        .zip(incoming)
        .zip(&joints[first_joint..])
    {
        let mismatch = before.tangent_at(1.0)?.get() - after.tangent_at(0.0)?.get();
        if norm(mismatch) * before.length().min(after.length()) > tol {
            corners.push(at);
        }
    }
    Ok(corners)
}

/// Where automatic tabs are counted from: the middle of the contour's
/// longest straight side, as arc length from its start. The side is found
/// by its geometry, with a side the start splits in two counted as one and
/// equal sides told apart by where they lie, so the tabs fall at the same
/// places wherever the contour starts and on every offset of it. A contour
/// with no straight side has no anchor.
fn anchor(contour: &Contour2, joints: &[f64], tol: f64) -> Option<f64> {
    let segments = contour.segments();
    let length = contour.length();
    let line = |segment: &Seg2| matches!(segment, Seg2::Line { .. });
    let (first, last) = (segments.first()?, segments.last()?);
    // The start may sit part-way along a straight side.
    let wraps = segments.len() > 1
        && line(first)
        && line(last)
        && first
            .tangent_at(0.0)
            .ok()
            .zip(last.tangent_at(1.0).ok())
            .is_some_and(|(a, b)| {
                norm(a.get() - b.get()) * first.length().min(last.length()) <= tol
            });
    let mut best: Option<(f64, Point2, f64)> = None;
    for (index, segment) in segments.iter().enumerate() {
        if !line(segment) || (wraps && index == 0) {
            continue;
        }
        let (side, from) = if wraps && index == segments.len() - 1 {
            (segment.length() + first.length(), segment.from())
        } else {
            (segment.length(), segment.from())
        };
        let to = if wraps && index == segments.len() - 1 {
            first.to()
        } else {
            segment.to()
        };
        let middle = from.midpoint(to);
        let along = (joints[index] + side / 2.0) % length;
        // Longest first; equal sides by the lower, then the leftmost, middle.
        let better = match best {
            None => true,
            Some((longest, at, _)) => {
                if (side - longest).abs() > tol {
                    side > longest
                } else if (middle.y - at.y).abs() > tol {
                    middle.y < at.y
                } else {
                    middle.x < at.x - tol
                }
            }
        };
        if better {
            best = Some((side, middle, along));
        }
    }
    best.map(|(_, _, along)| along)
}

fn automatic_centers(
    contour: &Contour2,
    count: usize,
    step: f64,
    seam: f64,
    corners: &[f64],
    corner: f64,
    anchor: Option<f64>,
) -> Result<Vec<f64>> {
    check_count(count)?;
    let length = contour.length();
    // Evenly spaced targets, one on the anchor, in order along the contour.
    // Without an anchor they sit half a spacing from the start.
    let spacing = length / count as f64;
    let mut ideals: Vec<f64> = (0..count)
        .map(|index| {
            let at = anchor.unwrap_or(spacing / 2.0) + index as f64 * spacing;
            if contour.is_closed() { at % length } else { at }
        })
        .collect();
    ideals.sort_by(f64::total_cmp);
    let mut limit = length - seam;
    let mut ranges = Vec::new();
    let mut lo = seam;
    // The last corner can constrain the start and the first corner can
    // constrain the end when their clearances reach across the seam.
    if contour.is_closed()
        && let Some(first) = corners.first()
    {
        lo = lo.max(corners[corners.len() - 1] - length + corner);
        limit = limit.min(length - (corner - first));
    }
    for &at in corners {
        let hi = (at - corner).min(limit);
        if lo <= hi {
            ranges.push((lo, hi));
        }
        lo = lo.max(at + corner);
    }
    if lo <= limit {
        ranges.push((lo, limit));
    }

    // Work backward to find the latest viable site for each tab. The
    // forward pass can then prefer evenly spaced sites without stranding
    // later tabs behind a blocked corner.
    let mut latest = vec![0.0; count];
    let mut bound = limit;
    for (placed, site) in latest.iter_mut().rev().enumerate() {
        let index = ranges.partition_point(|&(start, _)| start <= bound);
        if index == 0 {
            let ideal = ideals[count - 1 - placed];
            let path = if contour.is_closed() {
                "loop"
            } else {
                "open path"
            };
            return Err(tab_site(
                placed + 1,
                Some(contour.point_at(ideal)),
                format!(
                    "Only {placed} of {count} tabs fit this {path} with the requested width, ramps and clearances. The marker shows the next evenly spaced target."
                ),
            ));
        }
        *site = ranges[index - 1].1.min(bound);
        bound = *site - step;
    }
    let mut centers = Vec::with_capacity(count);
    let mut earliest = seam;
    for (index, last) in latest.into_iter().enumerate() {
        let ideal = ideals[index];
        let desired = ideal.clamp(earliest.min(last), last);
        let split = ranges.partition_point(|&(_, end)| end < desired);
        let site = [split.checked_sub(1), Some(split)]
            .into_iter()
            .flatten()
            .filter_map(|i| ranges.get(i))
            .filter_map(|&(start, end)| {
                let lo = earliest.max(start);
                let hi = last.min(end);
                (lo <= hi).then(|| desired.clamp(lo, hi))
            })
            .min_by(|a, b| (a - desired).abs().total_cmp(&(b - desired).abs()))
            .ok_or_else(|| {
                tab_site(
                    index + 1,
                    Some(contour.point_at(ideal)),
                    "No site meets the width, ramp and clearance requirements near the evenly spaced target.".into(),
                )
            })?;
        centers.push(site);
        earliest = site + step;
    }
    Ok(centers)
}

#[derive(Clone, Copy)]
struct TabSite {
    number: usize,
    along: f64,
}

impl TabSite {
    fn error(self, contour: &Contour2, reason: String) -> Plane2dError {
        tab_site(self.number, Some(contour.point_at(self.along)), reason)
    }
}

fn explicit_centers(
    contour: &Contour2,
    placement: &TabPlacement,
    length: f64,
    width: f64,
    joints: &[f64],
    tol: f64,
) -> Result<Vec<TabSite>> {
    let along = |at: f64| {
        if contour.is_closed() {
            at.rem_euclid(length)
        } else {
            at
        }
    };
    match placement {
        TabPlacement::ArcLengths(positions) => {
            check_count(positions.len())?;
            positions
                .iter()
                .enumerate()
                .map(|(index, &at)| {
                    let number = index + 1;
                    if (0.0..=length).contains(&at) {
                        Ok(TabSite {
                            number,
                            along: along(at),
                        })
                    } else {
                        let path = if contour.is_closed() {
                            "loop"
                        } else {
                            "open path"
                        };
                        Err(tab_site(
                            number,
                            None,
                            format!(
                                "The arc length {at:.3} mm falls outside the {length:.3} mm {path}."
                            ),
                        ))
                    }
                })
                .collect()
        }
        TabPlacement::Positions(positions) => {
            check_count(positions.len())?;
            positions
                .iter()
                .enumerate()
                .map(|(index, &p)| {
                    let number = index + 1;
                    let hit = project(contour, joints, p, (width / 2.0).max(tol))
                        .map_err(|error| tab_site(number, Some(p), error.to_string()))?;
                    Ok(TabSite {
                        number,
                        along: along(hit.along),
                    })
                })
                .collect()
        }
        TabPlacement::Count(_) | TabPlacement::Spacing(_) => unreachable!("automatic placement"),
    }
}

fn check_open_endpoints(
    contour: &Contour2,
    centers: &[TabSite],
    step: f64,
    reserve: f64,
) -> Result<()> {
    for &site in centers {
        let gap = site.along.min(contour.length() - site.along);
        if gap < reserve {
            return Err(site.error(contour, format!(
                "The center is {gap:.3} mm along the cutter path from an endpoint and needs {reserve:.3} mm."
            )));
        }
    }
    for pair in centers.windows(2) {
        let gap = pair[1].along - pair[0].along;
        if gap < step {
            return Err(overlap(contour, pair[1], pair[0], gap, step));
        }
    }
    Ok(())
}

fn overlap(contour: &Contour2, site: TabSite, other: TabSite, gap: f64, step: f64) -> Plane2dError {
    site.error(contour, format!("Its reserved space overlaps tab {}. The centers are {gap:.3} mm apart and need {step:.3} mm.", other.number))
}

fn explicit_seam(
    contour: &Contour2,
    centers: &[TabSite],
    step: f64,
    seam_reserve: f64,
    joints: &[f64],
    tol: f64,
) -> Result<f64> {
    let length = contour.length();
    let first = centers[0].along;
    let last = centers[centers.len() - 1].along;
    if centers.len() == 1 && length < step {
        return Err(centers[0].error(
            contour,
            format!("Its reserved space needs {step:.3} mm on a {length:.3} mm loop."),
        ));
    }
    let mut largest = (last, (length - last) + first);
    for pair in centers.windows(2) {
        let gap = pair[1].along - pair[0].along;
        if gap < step {
            return Err(overlap(contour, pair[1], pair[0], gap, step));
        }
        if gap > largest.1 {
            largest = (pair[0].along, gap);
        }
    }
    if (length - last) + first < step {
        return Err(overlap(
            contour,
            centers[0],
            centers[centers.len() - 1],
            (length - last) + first,
            step,
        ));
    }
    if first >= seam_reserve && length - last >= seam_reserve {
        return Ok(0.0);
    }
    if largest.1 / 2.0 < seam_reserve {
        return Err(Plane2dError::Topology(
            "explicit tabs leave no clear contour seam",
        ));
    }

    let midpoint = if largest.1 / 2.0 < length - largest.0 {
        largest.0 + largest.1 / 2.0
    } else {
        largest.1 / 2.0 - (length - largest.0)
    };
    // Avoid creating an unresolvably short segment near an existing joint.
    let index = joints.partition_point(|&at| at < midpoint);
    let snap = (largest.1 / 2.0 - seam_reserve).min(tol);
    Ok([index.checked_sub(1), Some(index)]
        .into_iter()
        .flatten()
        .filter_map(|i| joints.get(i))
        .copied()
        .chain(std::iter::once(length))
        .find(|&at| (at - midpoint).abs() <= snap)
        .map_or(midpoint, |at| at.rem_euclid(length)))
}

fn check_explicit_corners(
    contour: &Contour2,
    centers: &[TabSite],
    corners: &[f64],
    reserve: f64,
) -> Result<()> {
    if corners.is_empty() {
        return Ok(());
    }
    let length = contour.length();
    for &site in centers {
        let center = site.along;
        let next = corners.partition_point(|&at| at < center);
        let before = if next == 0 {
            if contour.is_closed() {
                (length - corners[corners.len() - 1]) + center
            } else {
                f64::INFINITY
            }
        } else {
            center - corners[next - 1]
        };
        let after = if next == corners.len() {
            if contour.is_closed() {
                (length - center) + corners[0]
            } else {
                f64::INFINITY
            }
        } else {
            corners[next] - center
        };
        let clearance = before.min(after);
        if clearance < reserve {
            return Err(site.error(contour, format!("The center is {clearance:.3} mm along the cutter path from a corner and needs {reserve:.3} mm.")));
        }
    }
    Ok(())
}

struct Projection {
    along: f64,
    point: Point2,
}

fn project(contour: &Contour2, starts: &[f64], p: Point2, limit: f64) -> Result<Projection> {
    if !p.is_finite() {
        return Err(GeomError::NonFinite {
            what: "tab position",
        }
        .into());
    }
    let mut best = None;
    let mut distance = f64::INFINITY;
    for (&segment, &start) in contour.segments().iter().zip(starts) {
        let hit = segment.closest_point(p);
        let error = norm(p - hit);
        if error < distance {
            distance = error;
            let length = segment.length();
            let local = if hit == segment.from() {
                0.0
            } else if hit == segment.to() {
                length
            } else {
                match segment {
                    Seg2::Line { from, to } => (hit - from).dot((to - from) / length),
                    Seg2::Arc {
                        from, center, ccw, ..
                    } => directed_angle(from - center, hit - center, ccw) * norm(from - center),
                }
            };
            best = Some(Projection {
                along: start + local.clamp(0.0, length),
                point: hit,
            });
        }
    }
    best.filter(|_| distance <= limit)
        .ok_or(Plane2dError::Topology(
            "tab position is too far from the selected contour",
        ))
}
