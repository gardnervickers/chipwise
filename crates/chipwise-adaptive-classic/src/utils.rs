// SPDX-License-Identifier: LGPL-2.1-or-later

/**************************************************************************
 *   Copyright (c) 2018 Kresimir Tusek <kresimir.tusek@gmail.com>          *
 *                                                                         *
 *   This file is part of the FreeCAD CAx development system.              *
 *                                                                         *
 *   This library is free software; you can redistribute it and/or         *
 *   modify it under the terms of the GNU Library General Public           *
 *   License as published by the Free Software Foundation; either          *
 *   version 2 of the License, or (at your option) any later version.      *
 *                                                                         *
 *   This library  is distributed in the hope that it will be useful,      *
 *   but WITHOUT ANY WARRANTY; without even the implied warranty of        *
 *   MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the         *
 *   GNU Library General Public License for more details.                  *
 *                                                                         *
 *   You should have received a copy of the GNU Library General Public     *
 *   License along with this library; see the file COPYING.LIB. If not,    *
 *   write to the Free Software Foundation, Inc., 59 Temple Place,         *
 *   Suite 330, Boston, MA  02111-1307, USA                                *
 *                                                                         *
 ***************************************************************************/

// Translated to Rust for Chipwise from FreeCAD src/Mod/CAM/libarea/Adaptive.cpp
// ("Utils - inline" and "Utils" sections, plus the Clipper1-compatibility wrappers at
// the top of the file).

use clipper2_rust::{
    EndType, FillRule, JoinType, Path64, Paths64, Point64, PointD, PointInPolygonResult,
    inflate_paths_64, point_in_polygon, simplify_path, simplify_paths,
};

pub(crate) const SAME_POINT_TOL_SQRD_SCALED: f64 = 4.0;

/// Matches CleanPolygons default distance in Clipper1 (sqrt(2))
pub(crate) const CLEAN_POLYGONS_TOLERANCE: f64 = 1.415;

pub(crate) const DBL_MAX: f64 = f64::MAX;

// ---------------------------------------------------------------------------
// C++ semantics helpers (not upstream functions)
// ---------------------------------------------------------------------------

/// `std::min(a, b)` for doubles: `(b < a) ? b : a`
#[inline]
pub(crate) fn cmin(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// `std::max(a, b)` for doubles: `(a < b) ? b : a`
#[inline]
pub(crate) fn cmax(a: f64, b: f64) -> f64 {
    if a < b { b } else { a }
}

/// `Point64(long, long)`: integral arguments, z = 0
#[inline]
pub(crate) fn p64(x: i64, y: i64) -> Point64 {
    Point64::new(x, y)
}

/// `Point64(double, double)`: Clipper2 rounds floating arguments (`std::round`), z = 0
#[inline]
pub(crate) fn p64r(x: f64, y: f64) -> Point64 {
    Point64::new(x.round() as i64, y.round() as i64)
}

/// `PointD(x, y)`
#[inline]
pub(crate) fn pd(x: f64, y: f64) -> PointD {
    PointD::new(x, y)
}

/// `Clipper2Lib::Union(subjects, fillrule)`
#[inline]
pub(crate) fn union1(subjects: &Paths64, fr: FillRule) -> Paths64 {
    clipper2_rust::union_subjects_64(subjects, fr)
}

/// `Clipper2Lib::Union(subjects, clips, fillrule)`
#[inline]
pub(crate) fn union2(subjects: &Paths64, clips: &Paths64, fr: FillRule) -> Paths64 {
    clipper2_rust::union_64(subjects, clips, fr)
}

/// `Clipper2Lib::Difference`
#[inline]
pub(crate) fn difference(subjects: &Paths64, clips: &Paths64, fr: FillRule) -> Paths64 {
    clipper2_rust::difference_64(subjects, clips, fr)
}

/// `Clipper2Lib::Intersect`
#[inline]
pub(crate) fn intersect(subjects: &Paths64, clips: &Paths64, fr: FillRule) -> Paths64 {
    clipper2_rust::intersect_64(subjects, clips, fr)
}

/// `Clipper2Lib::SimplifyPaths(paths, epsilon)` (closed by default)
#[inline]
pub(crate) fn simplify_paths_closed(paths: &Paths64, epsilon: f64) -> Paths64 {
    simplify_paths(paths, epsilon, true)
}

/// `Clipper2Lib::SimplifyPath(path, epsilon, isClosedPath)`
#[inline]
pub(crate) fn simplify_path64(path: &Path64, epsilon: f64, is_closed: bool) -> Path64 {
    simplify_path(path, epsilon, is_closed)
}

#[inline]
pub(crate) fn pip(pt: Point64, path: &Path64) -> PointInPolygonResult {
    point_in_polygon(pt, path)
}

// ---------------------------------------------------------------------------
// Upstream file-scope helpers
// ---------------------------------------------------------------------------

/// SimplifyPaths, then drops 2-point pancake paths
pub(crate) fn simplify_paths_filter_pancakes(paths: &Paths64, epsilon: f64) -> Paths64 {
    let mut result = simplify_paths(paths, epsilon, true);
    result.retain(|p| p.len() >= 3);
    result
}

/// Wrappers that preserve Clipper1 default offset behavior (arc_tolerance=0.25 absolute)
pub(crate) fn offset_paths(paths: &Paths64, delta: f64, et: EndType, jt: JoinType) -> Paths64 {
    inflate_paths_64(paths, delta, jt, et, 2.0, 0.25)
}

/// `OffsetPaths(paths, delta)` with the default EndType::Polygon, JoinType::Round
pub(crate) fn offset_paths_d(paths: &Paths64, delta: f64) -> Paths64 {
    offset_paths(paths, delta, EndType::Polygon, JoinType::Round)
}

pub(crate) fn offset_path(path: &Path64, delta: f64, et: EndType, jt: JoinType) -> Paths64 {
    inflate_paths_64(&vec![path.clone()], delta, jt, et, 2.0, 0.25)
}

//*****************************************
// Utils - inline
//*****************************************

#[inline]
pub(crate) fn distance_sqrd(pt1: &Point64, pt2: &Point64) -> f64 {
    let dx = (pt1.x - pt2.x) as f64;
    let dy = (pt1.y - pt2.y) as f64;
    dx * dx + dy * dy
}

#[inline]
pub(crate) fn average_dv(vec: &[f64]) -> f64 {
    let mut s = 0.0;
    let size = vec.len();
    if size == 0 {
        return 0.0;
    }
    for v in vec {
        s += *v;
    }
    s / size as f64
}

#[inline]
pub(crate) fn rotate(inp: &PointD, rad: f64) -> PointD {
    let c = chipwise_trig::cos(rad);
    let s = chipwise_trig::sin(rad);
    pd(c * inp.x - s * inp.y, s * inp.x + c * inp.y)
}

/// calculates path length for open path
#[inline]
pub(crate) fn path_length(path: &Path64) -> f64 {
    let mut len = 0.0;
    if path.len() < 2 {
        return len;
    }
    for i in 1..path.len() {
        len += distance_sqrd(&path[i - 1], &path[i]).sqrt();
    }
    len
}

#[inline]
pub(crate) fn direction_v(pt1: &Point64, pt2: &Point64) -> PointD {
    let dx = (pt2.x - pt1.x) as f64;
    let dy = (pt2.y - pt1.y) as f64;
    let l = (dx * dx + dy * dy).sqrt();
    if l < crate::NTOL {
        return pd(0.0, 0.0);
    }
    pd(dx / l, dy / l)
}

#[inline]
pub(crate) fn normalize_v(pt: &mut PointD) {
    let len = (pt.x * pt.x + pt.y * pt.y).sqrt();
    if len > crate::NTOL {
        pt.x /= len;
        pt.y /= len;
    }
}

#[inline]
pub(crate) fn get_path_direction_v(pth: &Path64, point_index: usize) -> PointD {
    if pth.len() < 2 {
        return pd(0.0, 0.0);
    }
    let p1 = &pth[if point_index > 0 {
        point_index - 1
    } else {
        pth.len() - 1
    }];
    let p2 = &pth[point_index];
    direction_v(p1, p2)
}

/// Returns true if points 'a' and 'b' are coincident or nearly so.
pub(crate) fn is_close(a: &Point64, b: &Point64) -> bool {
    (a.x - b.x).abs() <= 1 && (a.y - b.y).abs() <= 1
}

/// Remove coincident and almost-coincident points from paths.
pub(crate) fn filter_close_values(ppg: &mut Paths64) {
    for pth in ppg.iter_mut() {
        loop {
            // std::adjacent_find
            let mut found = None;
            for i in 0..pth.len().saturating_sub(1) {
                if is_close(&pth[i], &pth[i + 1]) {
                    found = Some(i);
                    break;
                }
            }
            match found {
                None => break,
                Some(i) => {
                    pth.remove(i);
                }
            }
        }
        // adjacent_find doesn't compare first with last element, so
        // do that manually.
        while pth.len() > 1 && is_close(&pth[0], &pth[pth.len() - 1]) {
            pth.pop();
        }
    }
}

//*****************************************
// Utils
//*****************************************

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BoundBox {
    pub min_x: i64,
    pub max_x: i64,
    pub min_y: i64,
    pub max_y: i64,
}

impl BoundBox {
    /// generic: first point
    pub(crate) fn from_point(p1: &Point64) -> Self {
        Self {
            min_x: p1.x,
            max_x: p1.x,
            min_y: p1.y,
            max_y: p1.y,
        }
    }

    pub(crate) fn set_first_point(&mut self, p1: &Point64) {
        self.min_x = p1.x;
        self.max_x = p1.x;
        self.min_y = p1.y;
        self.max_y = p1.y;
    }

    /// generic: subsequent points
    pub(crate) fn add_point(&mut self, pt: &Point64) {
        self.min_x = pt.x.min(self.min_x);
        self.max_x = pt.x.max(self.max_x);
        self.min_y = pt.y.min(self.min_y);
        self.max_y = pt.y.max(self.max_y);
    }

    /// line segment: two points
    pub(crate) fn from_segment(p1: &Point64, p2: &Point64) -> Self {
        let (min_x, max_x) = if p1.x < p2.x {
            (p1.x, p2.x)
        } else {
            (p2.x, p1.x)
        };
        let (min_y, max_y) = if p1.y < p2.y {
            (p1.y, p2.y)
        } else {
            (p2.y, p1.y)
        };
        Self {
            min_x,
            max_x,
            min_y,
            max_y,
        }
    }

    /// for circle: center and radius
    pub(crate) fn from_circle(center: &Point64, radius: i64) -> Self {
        Self {
            min_x: center.x - radius,
            max_x: center.x + radius,
            min_y: center.y - radius,
            max_y: center.y + radius,
        }
    }

    /// bounds check - intersection
    #[inline]
    pub(crate) fn collides_with(&self, bb2: &BoundBox) -> bool {
        self.min_x <= bb2.max_x
            && self.max_x >= bb2.min_x
            && self.min_y <= bb2.max_y
            && self.max_y >= bb2.min_y
    }

    /// bounds check -  contains
    #[inline]
    pub(crate) fn contains(&self, bb2: &BoundBox) -> bool {
        self.min_x <= bb2.min_x
            && self.max_x >= bb2.max_x
            && self.min_y <= bb2.min_y
            && self.max_y >= bb2.max_y
    }
}

pub(crate) fn get_path_nesting_level(path: &Path64, paths: &Paths64) -> i32 {
    let mut nesting = 0;
    for other in paths {
        if !path.is_empty() && pip(path[0], other) != PointInPolygonResult::IsOutside {
            nesting += 1;
        }
    }
    nesting
}

#[allow(dead_code)] // unused upstream as well
pub(crate) fn append_direct_child_paths(out_paths: &mut Paths64, path: &Path64, paths: &Paths64) {
    let nesting = get_path_nesting_level(path, paths);
    for other in paths {
        if !path.is_empty()
            && !other.is_empty()
            && pip(other[0], path) != PointInPolygonResult::IsOutside
            && get_path_nesting_level(other, paths) == nesting + 1
        {
            out_paths.push(other.clone());
        }
    }
}

pub(crate) fn average_direction(unity_vectors: &[PointD], output: &mut PointD) {
    output.x = 0.0;
    output.y = 0.0;
    // sum vectors
    for v in unity_vectors {
        output.x += v.x;
        output.y += v.y;
    }
    // normalize
    let magnitude = (output.x * output.x + output.y * output.y).sqrt();
    output.x /= magnitude;
    output.y /= magnitude;
}

/// `clamp` defaults to true upstream.
pub(crate) fn distance_point_to_line_seg_squared(
    p1: &Point64,
    p2: &Point64,
    pt: &Point64,
    closest_point: &mut Point64,
    pt_parameter: &mut f64,
    clamp: bool,
) -> f64 {
    let d21x = (p2.x - p1.x) as f64;
    let d21y = (p2.y - p1.y) as f64;
    let dp1x = (pt.x - p1.x) as f64;
    let dp1y = (pt.y - p1.y) as f64;
    let lseg_len_sqr = d21x * d21x + d21y * d21y;
    if lseg_len_sqr == 0.0 {
        // segment is zero length, return point to point distance
        *closest_point = *p1;
        *pt_parameter = 0.0;
        return dp1x * dp1x + dp1y * dp1y;
    }
    let mut parameter = dp1x * d21x + dp1y * d21y;
    if clamp {
        // clamp the parameter
        if parameter < 0.0 {
            parameter = 0.0;
        } else if parameter > lseg_len_sqr {
            parameter = lseg_len_sqr;
        }
    }
    // point on line at parameter
    *pt_parameter = parameter / lseg_len_sqr;
    closest_point.x = (p1.x as f64 + *pt_parameter * d21x) as i64;
    closest_point.y = (p1.y as f64 + *pt_parameter * d21y) as i64;
    // calculate distance from point on line to pt
    let dx = (pt.x - closest_point.x) as f64;
    let dy = (pt.y - closest_point.y) as f64;
    dx * dx + dy * dy // return distance squared
}

pub(crate) fn scale_up_paths(paths: &mut Paths64, scale_factor: i64) {
    for pth in paths.iter_mut() {
        for pt in pth.iter_mut() {
            pt.x *= scale_factor;
            pt.y *= scale_factor;
        }
    }
}

pub(crate) fn scale_down_paths(paths: &mut Paths64, scale_factor: i64) {
    for pth in paths.iter_mut() {
        for pt in pth.iter_mut() {
            pt.x /= scale_factor;
            pt.y /= scale_factor;
        }
    }
}

pub(crate) fn distance_point_to_paths_sqrd(
    paths: &Paths64,
    pt: &Point64,
    closest_point_on_path: &mut Point64,
    clp_path_index: &mut usize,
    clp_segment_index: &mut usize,
    clp_parameter: &mut f64,
) -> f64 {
    let mut min_dist_sq = DBL_MAX;
    // iterate though paths
    for (i, path) in paths.iter().enumerate() {
        let size = path.len();
        // iterate through segments
        for j in 0..size {
            let mut pt_par = 0.0;
            let mut clp = Point64::new(0, 0);
            let dist_sq = distance_point_to_line_seg_squared(
                &path[if j > 0 { j - 1 } else { size - 1 }],
                &path[j],
                pt,
                &mut clp,
                &mut pt_par,
                true,
            );
            if dist_sq < min_dist_sq {
                *clp_path_index = i;
                *clp_segment_index = j;
                *clp_parameter = pt_par;
                *closest_point_on_path = clp;
                min_dist_sq = dist_sq;
            }
        }
    }
    min_dist_sq
}

pub(crate) fn circle2_circle_intersect(
    c1: &Point64,
    c2: &Point64,
    radius: f64,
    intersections: &mut (PointD, PointD),
) -> bool {
    let dx = (c2.x - c1.x) as f64;
    let dy = (c2.y - c1.y) as f64;
    let d = (dx * dx + dy * dy).sqrt();
    if d < crate::NTOL {
        return false; // same center
    }
    if d >= radius {
        return false; // do not intersect, or intersect in one point (this case not relevant here)
    }
    let a_2 = (4.0 * radius * radius - d * d).sqrt() / 2.0;
    intersections.0 = pd(
        0.5 * (c1.x + c2.x) as f64 - dy * a_2 / d,
        0.5 * (c1.y + c2.y) as f64 + dx * a_2 / d,
    );
    intersections.1 = pd(
        0.5 * (c1.x + c2.x) as f64 + dy * a_2 / d,
        0.5 * (c1.y + c2.y) as f64 - dx * a_2 / d,
    );
    true
}

/// if more intersections returned, first is closer to p1; `clamp` defaults to true upstream
pub(crate) fn line2_circle_intersect(
    c: &Point64,
    radius: f64,
    p1: &PointD,
    p2: &PointD,
    result: &mut Vec<PointD>,
    clamp: bool,
) -> bool {
    let dx = p2.x - p1.x;
    let dy = p2.y - p1.y;
    let lcx = p1.x - c.x as f64;
    let lcy = p1.y - c.y as f64;
    let a = dx * dx + dy * dy;
    let b = 2.0 * dx * lcx + 2.0 * dy * lcy;
    let cc = lcx * lcx + lcy * lcy - radius * radius;
    let mut sq = b * b - 4.0 * a * cc;
    if sq < 0.0 {
        return false; // no solution
    }
    sq = sq.sqrt();
    let t1 = (-b - sq) / (2.0 * a);
    let t2 = (-b + sq) / (2.0 * a);
    result.clear();
    if (t1 >= 0.0 && t1 <= 1.0) || !clamp {
        result.push(pd(p1.x + t1 * dx, p1.y + t1 * dy));
    }
    if (t2 >= 0.0 && t2 <= 1.0) || !clamp {
        result.push(pd(p1.x + t2 * dx, p1.y + t2 * dy));
    }
    !result.is_empty()
}

/// calculate center point of polygon
pub(crate) fn compute_2d_polygon_centroid(vertices: &Path64) -> Point64 {
    let mut cx = 0.0;
    let mut cy = 0.0;
    let mut signed_area = 0.0;
    let size = vertices.len();
    for i in 0..size {
        let x0 = vertices[i].x as f64;
        let y0 = vertices[i].y as f64;
        let x1 = vertices[(i + 1) % size].x as f64;
        let y1 = vertices[(i + 1) % size].y as f64;
        let a = x0 * y1 - x1 * y0;
        signed_area += a;
        cx += (x0 + x1) * a;
        cy += (y0 + y1) * a;
    }

    signed_area *= 0.5;
    cx /= 6.0 * signed_area;
    cy /= 6.0 * signed_area;
    p64(cx as i64, cy as i64)
}

/// point must be within first path (boundary) and must not be within all other paths (holes)
pub(crate) fn is_point_within_cut_region(tool_bound_paths: &Paths64, point: &Point64) -> bool {
    let mut inside = false;
    for p in tool_bound_paths {
        if pip(*point, p) != PointInPolygonResult::IsOutside {
            inside = !inside;
        }
    }
    inside
}

/// finds intersection of line segment with line segment
pub(crate) fn intersection_point(
    s1p1: &Point64,
    s1p2: &Point64,
    s2p1: &Point64,
    s2p2: &Point64,
    intersection: &mut Point64,
) -> bool {
    let s1dx = (s1p2.x - s1p1.x) as f64;
    let s1dy = (s1p2.y - s1p1.y) as f64;
    let s2dx = (s2p2.x - s2p1.x) as f64;
    let s2dy = (s2p2.y - s2p1.y) as f64;
    let d = s1dy * s2dx - s2dy * s1dx;
    if d.abs() < crate::NTOL {
        return false; // lines are parallel
    }

    let lpdx = (s1p1.x - s2p1.x) as f64;
    let lpdy = (s1p1.y - s2p1.y) as f64;
    let p1d = s2dy * lpdx - s2dx * lpdy;
    let p2d = s1dy * lpdx - s1dx * lpdy;
    if (d < 0.0) && (p1d < d || p1d > 0.0 || p2d < d || p2d > 0.0) {
        return false; // intersection not within segment1
    }
    if (d > 0.0) && (p1d < 0.0 || p1d > d || p2d < 0.0 || p2d > d) {
        return false; // intersection not within segment2
    }
    let t = p1d / d;
    *intersection = p64(
        (s1p1.x as f64 + s1dx * t) as i64,
        (s1p1.y as f64 + s1dy * t) as i64,
    );
    true
}

/// finds one/first intersection of line segment with paths
#[allow(dead_code)] // unused upstream as well
pub(crate) fn intersection_point_paths(
    paths: &Paths64,
    p1: &Point64,
    p2: &Point64,
    intersection: &mut Point64,
) -> bool {
    let seg_bb = BoundBox::from_segment(p1, p2);
    for path in paths {
        let size = path.len();
        if size < 2 {
            continue;
        }
        let mut path_bb = BoundBox::from_point(&path[0]);
        for j in 0..size {
            let pp2 = &path[j];

            // box check for performance
            path_bb.add_point(pp2);
            if !path_bb.collides_with(&seg_bb) {
                continue;
            }

            let pp1 = &path[if j > 0 { j - 1 } else { size - 1 }];
            let ldy = (p2.y - p1.y) as f64;
            let ldx = (p2.x - p1.x) as f64;
            let pdx = (pp2.x - pp1.x) as f64;
            let pdy = (pp2.y - pp1.y) as f64;
            let d = ldy * pdx - pdy * ldx;
            if d.abs() < crate::NTOL {
                continue; // lines are parallel
            }

            let lpdx = (p1.x - pp1.x) as f64;
            let lpdy = (p1.y - pp1.y) as f64;
            let p1d = pdy * lpdx - pdx * lpdy;
            let p2d = ldy * lpdx - ldx * lpdy;
            if (d < 0.0) && (p1d < d || p1d > 0.0 || p2d < d || p2d > 0.0) {
                continue; // intersection not within segment
            }
            if (d > 0.0) && (p1d < 0.0 || p1d > d || p2d < 0.0 || p2d > d) {
                continue; // intersection not within segment
            }
            let t = p1d / d;
            *intersection = p64(
                (p1.x as f64 + ldx * t) as i64,
                (p1.y as f64 + ldy * t) as i64,
            );
            return true;
        }
    }
    false
}

pub(crate) fn smooth_paths(paths: &mut Paths64, step_size: f64, point_count: i64, iterations: i64) {
    let mut output: Paths64 = vec![Path64::new(); paths.len()];
    const SCALE: i64 = 1000;
    let step_scaled = step_size * SCALE as f64;

    scale_up_paths(paths, SCALE);
    let mut points: Vec<(usize /*path index*/, Point64)> = Vec::new();
    for i in 0..paths.len() {
        for pt in paths[i].iter() {
            let pt = *pt;
            if points.is_empty() {
                points.push((i, pt));
                continue;
            }
            let back = *points.last().unwrap();
            let last_pt = back.1;

            let l = distance_sqrd(&last_pt, &pt).sqrt();

            if l < 0.5 * step_scaled {
                if points.len() > 1 {
                    points.pop();
                }
                points.push((i, pt));
                continue;
            }
            let last_path_index = back.0;
            let steps = ((l / step_scaled) as i64).max(1);
            let left = point_count * iterations * 2;
            let right = steps - point_count * iterations * 2;
            // for (long idx = 0; idx <= steps; idx++) { if (idx > left && idx < right)
            //   { idx = right; continue; } ... }  -- note `continue` still increments idx
            let mut idx: i64 = 0;
            while idx <= steps {
                if idx > left && idx < right {
                    idx = right;
                    idx += 1;
                    continue;
                }
                let p = idx as f64 / steps as f64;
                let ptx = p64(
                    (last_pt.x as f64 + (pt.x - last_pt.x) as f64 * p) as i64,
                    (last_pt.y as f64 + (pt.y - last_pt.y) as f64 * p) as i64,
                );

                if idx == 0 && distance_sqrd(&back.1, &ptx) < SCALE as f64 && points.len() > 1 {
                    points.pop();
                }

                if p < 0.5 {
                    points.push((last_path_index, ptx));
                } else {
                    points.push((i, ptx));
                }
                idx += 1;
            }
        }
    }
    if points.is_empty() {
        return;
    }
    let size = points.len() as i64;
    for _iter in 0..iterations {
        for i in 1..size - 1 {
            let cp = points[i as usize].1;
            let mut avg_point = cp;
            let mut cnt: i64 = 1;

            let mut pts_to_average = point_count;
            if i <= pts_to_average {
                pts_to_average = (i - 1).max(0);
            } else if i + pts_to_average >= size - 1 {
                pts_to_average = size - 1 - i;
            }
            for j in (i - pts_to_average)..=(i + pts_to_average) {
                if j == i {
                    continue;
                }
                let mut index = j;
                if index < 0 {
                    index = 0;
                }
                if index >= size {
                    index = size - 1;
                }
                let p = points[index as usize].1;
                avg_point.x += p.x;
                avg_point.y += p.y;
                cnt += 1;
            }
            let cpm = &mut points[i as usize].1;
            cpm.x = avg_point.x / cnt;
            cpm.y = avg_point.y / cnt;
        }
    }

    for pr in &points {
        output[pr.0].push(pr.1);
    }
    for i in 0..paths.len() {
        paths[i] = simplify_path64(&output[i], 1.4 * SCALE as f64, false);
    }
    scale_down_paths(paths, SCALE);
}

/// PopNextFinishingPass: Select and remove the next finishing pass to execute.
/// Returns true for a closed path (rotated to start near `p1`, advanced by
/// `extra_distance_around`), false for an open path or when nothing remains.
pub(crate) fn pop_next_finishing_pass(
    closed_finishing_paths: &mut Paths64,
    open_finishing_paths: &mut Paths64,
    p1: Point64,
    result: &mut Path64,
    mut extra_distance_around: f64,
) -> bool {
    // Early return if no paths remain in either list
    if closed_finishing_paths.is_empty() && open_finishing_paths.is_empty() {
        result.clear();
        return false;
    }

    let mut min_dist_sqrd = DBL_MAX;
    let mut closest_path_index = 0usize;
    let mut closest_point_index = 0usize;
    let mut closest_is_closed = !closed_finishing_paths.is_empty();

    // Search through closed finishing paths (can start at any point)
    for (path_index, path) in closed_finishing_paths.iter().enumerate() {
        for (i, q) in path.iter().enumerate() {
            let dist = distance_sqrd(&p1, q);
            if dist < min_dist_sqrd {
                min_dist_sqrd = dist;
                closest_path_index = path_index;
                closest_point_index = i;
                closest_is_closed = true;
            }
        }
    }

    // Search through open finishing paths (can only start at first vertex)
    for (path_index, path) in open_finishing_paths.iter().enumerate() {
        if !path.is_empty() {
            let dist = distance_sqrd(&p1, &path[0]);
            if dist < min_dist_sqrd {
                min_dist_sqrd = dist;
                closest_path_index = path_index;
                closest_point_index = 0;
                closest_is_closed = false;
            }
        }
    }

    // Handle open path: copy as-is (no rotation) and remove from list
    if !closest_is_closed {
        *result = open_finishing_paths.remove(closest_path_index); // Copy path as-is
        return false; // Return false to indicate open path
    }

    // Handle closed path: rotate to start at closest point and remove from list
    let closest_path = closed_finishing_paths.remove(closest_path_index);
    result.clear();

    // Apply extraDistanceAround to advance further along the path before starting
    // Interpolate as needed
    while extra_distance_around > 0.0 {
        let nexti = (closest_point_index + 1) % closest_path.len();
        let q1 = closest_path[closest_point_index];
        let q2 = closest_path[nexti];
        let dist_to_next = distance_sqrd(&q1, &q2).sqrt();
        closest_point_index = nexti;

        if dist_to_next <= extra_distance_around {
            extra_distance_around -= dist_to_next;
        } else {
            // Interpolate to produce the first vertex
            let interp = extra_distance_around / dist_to_next; // Fraction along the edge
            let interpolated = Point64::new_z(
                (q1.x as f64 * (1.0 - interp) + q2.x as f64 * interp) as i64,
                (q1.y as f64 * (1.0 - interp) + q2.y as f64 * interp) as i64,
                q1.z,
            );
            result.push(interpolated);
            extra_distance_around = 0.0;
        }
    }

    // Output the remaining points from that start poitn
    for offset in 0..closest_path.len() {
        let index = (closest_point_index + offset) % closest_path.len();
        result.push(closest_path[index]);
    }

    true // Return true to indicate closed path
}

pub(crate) fn deduplicate_paths(inputs: &Paths64, outputs: &mut Paths64) {
    outputs.clear();
    for new_pth in inputs {
        let mut duplicate = false;
        // if all points of new path exist on some of the old paths, path is considered duplicate
        for old_pth in outputs.iter() {
            let mut all_points_exists = true;
            for pt1 in new_pth {
                let mut point_exists = false;
                for pt2 in old_pth {
                    if distance_sqrd(pt1, pt2) < SAME_POINT_TOL_SQRD_SCALED {
                        point_exists = true;
                        break;
                    }
                }
                if !point_exists {
                    all_points_exists = false;
                    break;
                }
            }
            if all_points_exists {
                duplicate = true;
                break;
            }
        }

        if !duplicate && !new_pth.is_empty() {
            outputs.push(new_pth.clone());
        }
    }
}

/// `ConnectPaths(Paths64 input, Paths64& output)`: input is taken by value upstream.
pub(crate) fn connect_paths(mut input: Paths64, output: &mut Paths64) {
    output.clear();
    let mut new_path = true;
    let mut joined = Path64::new();
    while !input.is_empty() {
        if new_path {
            if !joined.is_empty() {
                output.push(joined.clone());
            }
            joined.clear();
            joined.extend(input[0].iter().copied());
            input.remove(0);
            new_path = false;
        }
        let mut any_match = false;
        for i in 0..input.len() {
            let n_front = input[i][0];
            let n_back = *input[i].last().unwrap();
            let j_front = joined[0];
            let j_back = *joined.last().unwrap();
            if distance_sqrd(&n_front, &j_back) < SAME_POINT_TOL_SQRD_SCALED {
                let n = input.remove(i);
                joined.extend(n);
                any_match = true;
                break;
            } else if distance_sqrd(&n_back, &j_back) < SAME_POINT_TOL_SQRD_SCALED {
                let mut n = input.remove(i);
                n.reverse();
                joined.extend(n);
                any_match = true;
                break;
            } else if distance_sqrd(&n_front, &j_front) < SAME_POINT_TOL_SQRD_SCALED {
                let n = input.remove(i);
                for pt in n {
                    joined.insert(0, pt);
                }
                any_match = true;
                break;
            } else if distance_sqrd(&n_back, &j_front) < SAME_POINT_TOL_SQRD_SCALED {
                let mut n = input.remove(i);
                n.reverse();
                for pt in n {
                    joined.insert(0, pt);
                }
                any_match = true;
                break;
            }
        }
        if !any_match {
            new_path = true;
        }
    }
    if !joined.is_empty() {
        output.push(joined);
    }
}
