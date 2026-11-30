// SPDX-License-Identifier: MIT
// Copyright (c) 2026 camlib contributors
// Adapted arc-preserving subdivision from camlib src/profiles.rs.
// See LICENSE.camlib.md.

use super::{Contour2, Plane2dError, Result, Seg2, check_tolerance};
use crate::GeomError;

impl Seg2 {
    /// Extracts a directed piece between two fractions in `[0, 1]`.
    ///
    /// Circular pieces retain the original center and direction up to
    /// floating-point roundoff. Equal fractions cannot form a segment.
    pub fn subsegment(self, from: f64, to: f64, tol: f64) -> Result<Self> {
        check_tolerance(tol)?;
        if !(0.0 <= from && from < to && to <= 1.0) {
            return Err(Plane2dError::Topology(
                "segment fractions must be strictly increasing within [0, 1]",
            ));
        }
        let tol = tol.max(self.roundoff());
        self.validate(tol)?;
        let piece = trim_segment(self, from, to)?;
        piece.validate(tol.max(piece.roundoff()))?;
        Ok(piece)
    }
}

impl Contour2 {
    /// Extracts the increasing arc-length interval `[start_mm, end_mm]`.
    ///
    /// Passing the entire chain preserves its original closure. Every proper
    /// piece is open, with the original line and arc primitives.
    pub fn sub_contour(&self, start_mm: f64, end_mm: f64, tol: f64) -> Result<Self> {
        check_tolerance(tol)?;
        let length = self.length();
        if !(0.0 <= start_mm && start_mm < end_mm && end_mm <= length) {
            return Err(Plane2dError::Topology(
                "sub-contour interval must be increasing and on the contour",
            ));
        }
        if start_mm == 0.0 && end_mm == length {
            return Ok(self.clone());
        }
        PathSections::new(self, tol).slice(start_mm, end_mm)
    }

    /// Partitions the chain at strictly increasing interior arc lengths.
    ///
    /// Output is in traversal order and preserves line and arc primitives.
    /// For a closed input the first and last pieces still meet at the seam.
    pub fn split_at(&self, cuts_mm: &[f64], tol: f64) -> Result<Vec<Self>> {
        check_tolerance(tol)?;
        if cuts_mm.is_empty() {
            return Ok(vec![self.clone()]);
        }
        let length = self.length();
        let mut sections = PathSections::new(self, tol);
        let mut start = 0.0;
        let mut pieces = Vec::with_capacity(cuts_mm.len() + 1);
        for &cut in cuts_mm {
            if !(start < cut && cut < length) {
                return Err(Plane2dError::Topology(
                    "split points must be strictly increasing interior arc lengths",
                ));
            }
            pieces.push(sections.slice(start, cut)?);
            start = cut;
        }
        pieces.push(sections.slice(start, length)?);
        Ok(pieces)
    }
}

struct PathSections<'a> {
    source: &'a Contour2,
    index: usize,
    segment_start: f64,
    tol: f64,
}

impl<'a> PathSections<'a> {
    fn new(source: &'a Contour2, tol: f64) -> Self {
        Self {
            source,
            index: 0,
            segment_start: 0.0,
            tol: tol.max(source.roundoff()),
        }
    }

    fn slice(&mut self, start: f64, end: f64) -> Result<Contour2> {
        let mut segments = Vec::new();
        loop {
            let segment = self.source.segments()[self.index];
            let length = segment.length();
            let segment_end = self.segment_start + length;
            if segment_end == self.segment_start {
                return Err(Plane2dError::Resolution(
                    "segment length is below contour arc-length resolution",
                ));
            }
            if start < segment_end {
                let from = ((start - self.segment_start) / length).clamp(0.0, 1.0);
                let to = if end >= segment_end {
                    1.0
                } else {
                    ((end - self.segment_start) / length).clamp(0.0, 1.0)
                };
                segments.push(trim_segment(segment, from, to)?);
            }
            if end <= segment_end {
                break;
            }
            self.index += 1;
            self.segment_start = segment_end;
        }
        Contour2::new(segments, false, self.tol)?
            .with_source_approximation(self.source.approximation())
    }
}

fn trim_segment(segment: Seg2, from: f64, to: f64) -> Result<Seg2> {
    if from == 0.0 && to == 1.0 {
        return Ok(segment);
    }
    let a = segment.point_at(from);
    let b = segment.point_at(to);
    if a == b || from >= to {
        return Err(GeomError::Degenerate {
            what: "trimmed planar segment",
            value_mm: 0.0,
        }
        .into());
    }
    match segment {
        Seg2::Line { .. } => Ok(Seg2::Line { from: a, to: b }),
        Seg2::Arc { center, ccw, .. } => {
            let arc = Seg2::Arc {
                from: a,
                to: b,
                center,
                ccw,
            };
            if (arc.sweep() - segment.sweep() * (to - from)).abs() > std::f64::consts::PI {
                return Err(Plane2dError::Resolution(
                    "trim changes the arc sweep branch",
                ));
            }
            Ok(arc)
        }
    }
}
