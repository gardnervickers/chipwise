// SPDX-License-Identifier: MIT
// Adapts source boundary ownership from camlib src/profiles.rs.
// See LICENSE.camlib.md.

use super::contour::norm;
use super::edges::ClearancePartition;
use super::{Approximation, Contour2, OffsetOptions, Plane2dError, Region2, Result, Seg2};
use crate::GeomError;
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Identifies a boundary by its indices in a canonical [Region2].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBoundary {
    /// Component index.
    pub component: usize,
    /// Hole index, or `None` for the component's outer boundary.
    pub hole: Option<usize>,
}

/// Geometric side of one closed boundary, independent of its traversal direction.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSide {
    /// Toward the area enclosed by the loop, including the void side of a hole.
    Inside,
    /// Away from the area enclosed by the loop.
    Outside,
    /// Use the source boundary unchanged.
    On,
}

/// One profile ring request. Repeating the request repeats the same ring geometry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileOffsetRequest {
    /// Source boundary.
    pub boundary: ProfileBoundary,
    /// Side relative to the enclosed area of the selected loop.
    pub side: ProfileSide,
    /// Nonnegative cutter-centre distance in millimetres, zero for [ProfileSide::On].
    pub distance_mm: f64,
}

/// Result topology for one source boundary.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileTopology {
    /// One ring survives. Local loss can still occur.
    Single,
    /// Several rings survive, including any newly formed holes.
    Split,
    /// The entire source boundary disappeared.
    Collapsed,
}

/// Rings and source loss for a profile request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileOffset {
    /// The original request.
    pub request: ProfileOffsetRequest,
    /// Closed tool-centre contours. Outer rings follow the source winding.
    pub rings: Vec<Contour2>,
    /// Topology of the offset.
    pub topology: ProfileTopology,
    /// Arc-length intervals, in millimetres along the source contour, whose
    /// nominal normal offset is absent from the returned rings by more than
    /// the construction and comparison error. Includes ordinary corner trims
    /// as well as unreachable features. Sorted in source traversal order.
    pub lost_source_mm: Vec<Range<f64>>,
    /// Error budget for the returned rings.
    pub approximation: Approximation,
}

impl Region2 {
    /// Offsets the selected loops independently, retaining every requested
    /// result in order. The distance is applied to the original loop each
    /// time, so repeating a distance can be used for spring passes.
    ///
    /// Other boundaries do not constrain this construction. The caller can
    /// use filled-region offsets and Booleans to define the allowed tool-centre
    /// area when there are neighbouring parts, islands or keep-outs.
    pub fn offset_profiles(
        &self,
        requests: &[ProfileOffsetRequest],
        options: OffsetOptions,
    ) -> Result<Vec<ProfileOffset>> {
        let tol = options.checked_tolerance()?;
        requests
            .iter()
            .map(|&request| self.offset_profile(request, options, tol))
            .collect()
    }

    fn offset_profile(
        &self,
        request: ProfileOffsetRequest,
        options: OffsetOptions,
        tol: f64,
    ) -> Result<ProfileOffset> {
        let index_error = || Plane2dError::Topology("profile boundary index is out of range");
        let component = self
            .components()
            .get(request.boundary.component)
            .ok_or_else(index_error)?;
        let source = match request.boundary.hole {
            Some(index) => component.holes.get(index).ok_or_else(index_error)?,
            None => &component.outer,
        };
        let distance = request.distance_mm;
        let max = if request.side == ProfileSide::On {
            0.0
        } else {
            1e6
        };
        if !distance.is_finite() || !(0.0..=max).contains(&distance) {
            return Err(GeomError::OutOfRange {
                what: "profile offset distance",
                value: distance,
                min: 0.0,
                max,
            }
            .into());
        }
        if distance == 0.0 {
            return Ok(ProfileOffset {
                request,
                rings: vec![source.clone()],
                topology: ProfileTopology::Single,
                lost_source_mm: Vec::new(),
                approximation: self.approximation(),
            });
        }

        let outline = Self::from_contours(vec![source.clone()], tol)?;
        let delta = match request.side {
            ProfileSide::Inside => -distance,
            ProfileSide::Outside => distance,
            ProfileSide::On => unreachable!("a validated on-boundary request has zero distance"),
        };
        let offset = outline.offset(delta, options)?;
        let mut approximation = self.approximation();
        approximation.chord_error_mm +=
            (offset.approximation.chord_error_mm - outline.approximation().chord_error_mm).max(0.0);
        approximation.quantization_grid_mm += (offset.approximation.quantization_grid_mm
            - outline.approximation().quantization_grid_mm)
            .max(0.0);
        approximation.normalization_error_mm += (offset.approximation.normalization_error_mm
            - outline.approximation().normalization_error_mm)
            .max(0.0);
        if !approximation.valid() {
            return Err(Plane2dError::Resolution(
                "profile offset error is not representable",
            ));
        }
        let ccw = source.is_ccw();
        let rings: Vec<_> = offset
            .region
            .contours()
            .map(|contour| {
                if ccw {
                    contour.clone()
                } else {
                    contour.reversed()
                }
            })
            .collect();
        let topology = match rings.len() {
            0 => ProfileTopology::Collapsed,
            1 => ProfileTopology::Single,
            _ => ProfileTopology::Split,
        };
        let local_error = (offset.approximation.total_error_mm()
            - outline.approximation().total_error_mm())
        .max(0.0);
        let lost_source_mm = if rings.is_empty() {
            std::iter::once(0.0..source.length()).collect()
        } else {
            lost_intervals(source, &offset.region, delta, tol + local_error)?
        };
        Ok(ProfileOffset {
            request,
            rings,
            topology,
            lost_source_mm,
            approximation,
        })
    }
}

fn lost_intervals(
    source: &Contour2,
    offset: &Region2,
    delta: f64,
    band: f64,
) -> Result<Vec<Range<f64>>> {
    let partition = ClearancePartition::new(offset);
    let left = if source.is_ccw() { -delta } else { delta };
    let mut lost: Vec<Range<f64>> = Vec::new();
    let mut start = 0.0;
    for &segment in source.segments() {
        let length = segment.length();
        let mut missing = Vec::new();
        if let Some(nominal) = normal_offset(segment, left)? {
            for (threshold, below) in [(-band.next_up(), true), (band, false)] {
                for (interval, at_or_below) in partition.intervals(nominal, threshold)? {
                    if at_or_below == below {
                        missing.push(interval);
                    }
                }
            }
            missing.sort_by(|a, b| a.start.total_cmp(&b.start));
        } else {
            missing.push(0.0..1.0);
        }
        for interval in missing {
            let range = start + interval.start * length..start + interval.end * length;
            if let Some(previous) = lost.last_mut().filter(|p| p.end >= range.start) {
                previous.end = previous.end.max(range.end);
            } else if range.start < range.end {
                lost.push(range);
            }
        }
        start += length;
    }
    Ok(lost)
}

fn normal_offset(segment: Seg2, left: f64) -> Result<Option<Seg2>> {
    Ok(match segment {
        Seg2::Line { from, to } => {
            let shift = segment.tangent_at(0.0)?.perp().get() * left;
            let result = Seg2::Line {
                from: from + shift,
                to: to + shift,
            };
            (result.from() != result.to()).then_some(result)
        }
        Seg2::Arc {
            from,
            to,
            center,
            ccw,
        } => {
            let radius_change = if ccw { -left } else { left };
            let shift = |p: crate::Point2| {
                let radial = p - center;
                p + radial * (radius_change / norm(radial))
            };
            if norm(from - center) + radius_change <= 0.0 {
                return Ok(None);
            }
            let start = shift(from);
            let end = shift(to);
            (start != center && end != center && (from == to || start != end)).then_some(
                Seg2::Arc {
                    from: start,
                    to: end,
                    center,
                    ccw,
                },
            )
        }
    })
}
