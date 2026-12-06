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
// (PathIntersectArea, struct IterateNextStepOutput, Adaptive2d::ProcessPolyNode and
// its lambdas iterateNextStep, initToolDir, _getEngagePoint, getEngagePoint).
//
// The C++ lambdas capture ProcessPolyNode's locals by reference. Here the captured
// locals live in `PolyNode` and each lambda is a method taking it explicitly.

use std::f64::consts::PI;

use clipper2_rust::{
    ClipType, Clipper64, EndType, FillRule, JoinType, Path64, Paths64, Point64, PointD, area,
    is_positive,
};

use crate::cleared_area::ClearedArea;
use crate::cpp_sort::cpp_sort;
use crate::interpolation::{InterpItem, Interpolation};
use crate::utils::{
    CLEAN_POLYGONS_TOLERANCE, DBL_MAX, average_direction, average_dv, cmax, cmin,
    compute_2d_polygon_centroid, difference, direction_v, distance_point_to_paths_sqrd,
    distance_sqrd, get_path_direction_v, get_path_nesting_level, is_point_within_cut_region,
    offset_path, offset_paths_d, p64, pd, pop_next_finishing_pass, rotate, simplify_path64,
    simplify_paths_closed, union1,
};
use crate::{Adaptive2d, AdaptiveOutput, DPoint, MotionType, NTOL, TPath, TPaths};

/// performs the intersection of the path (subject) and the area (obj), preserving
/// orientation and (closed-path) connectivity. `isClosed` defaults to true upstream.
pub(crate) fn path_intersect_area(subject: &Path64, obj: &Paths64, is_closed: bool) -> Paths64 {
    // local copies, since the z-data below must be overwritten
    let mut indexed_subject = subject.clone();
    let mut clip_obj = obj.clone();

    if is_closed {
        // close path explicitly before treating it as open
        indexed_subject.push(indexed_subject[0]);
    }

    // init z-data: p[i].z = 2 * i + 1, and new points are the average of their neighbors
    // this ensures new points have unique z but come between the points they're made from
    for (i, p) in indexed_subject.iter_mut().enumerate() {
        p.z = (i * 2 + 1) as i64;
    }
    for path in clip_obj.iter_mut() {
        for p in path.iter_mut() {
            p.z = 0;
        }
    }
    let zfill = |e1b: &Point64, e1t: &Point64, e2b: &Point64, e2t: &Point64, p: &mut Point64| {
        // If the x/y value is an exact match preserve z
        if e1b.z != 0 && e1b.x == p.x && e1b.y == p.y {
            p.z = e1b.z;
        } else if e1t.z != 0 && e1t.x == p.x && e1t.y == p.y {
            p.z = e1t.z;
        } else if e2b.z != 0 && e2b.x == p.x && e2b.y == p.y {
            p.z = e2b.z;
        } else if e2t.z != 0 && e2t.x == p.x && e2t.y == p.y {
            p.z = e2t.z;
        }
        // Otherwise, set the z to the even number in between
        else if e1b.z != 0 && e1t.z != 0 {
            p.z = (e1b.z + e1t.z) / 2;
        } else if e2b.z != 0 && e2t.z != 0 {
            p.z = (e2b.z + e2t.z) / 2;
        }
    };

    let mut clip = Clipper64::new();
    clip.set_z_callback(zfill);
    clip.add_open_subject(&vec![indexed_subject.clone()]);
    clip.add_clip(&clip_obj);
    let mut closed = Paths64::new();
    let mut diff = Paths64::new();
    clip.execute(
        ClipType::Intersection,
        FillRule::EvenOdd,
        &mut closed,
        Some(&mut diff),
    );

    // restore orientation
    for p in diff.iter_mut() {
        let mut i = 0usize;
        while i < p.len().wrapping_sub(1) {
            if p[i].z != 0 && p[i + 1].z != 0 {
                if p[i].z + 1 != p[i + 1].z && p[i].z + 2 != p[i + 1].z {
                    p.reverse();
                }

                break;
            }
            i += 1;
        }
    }

    // collect result, joining any path that goes through the end point
    let zstart: i32 = 1;
    let zend: i32 = (indexed_subject.len() * 2 - 1) as i32;
    let mut start: Option<Path64> = None;
    let mut end: Option<Path64> = None;
    let mut result = Paths64::new();
    for p in diff {
        if p[0].z == zstart as i64 {
            start = Some(p);
        } else if p.last().unwrap().z == zend as i64 {
            end = Some(p);
        } else {
            result.push(p);
        }
    }
    match (start, end) {
        (Some(start), Some(end)) => {
            let mut joined = end;
            // append points from start, skipping the first, which is a repeat
            joined.extend(start.into_iter().skip(1));
            result.push(joined);
        }
        (start, end) => {
            if let Some(s) = start {
                result.push(s);
            }
            if let Some(e) = end {
                result.push(e);
            }
        }
    }

    result
}

#[derive(Clone, Copy, Debug)]
struct IterateNextStepOutput {
    iteration_angle: Option<f64>,
    too_many_iterations: bool,
    failed: bool,
    area: f64,
    error_fraction: f64,
    new_tool_pos: Point64,
    new_tool_dir: PointD,
}

/// ProcessPolyNode locals captured by reference by its lambdas.
struct PolyNode {
    entry_point: Point64,
    tool_bound_paths: Paths64,
    tbp_minus: Paths64,
    cleared: ClearedArea,
    step_scaled: i64,
    to_clear_path: Path64,
    clp: Point64,
    clp_path_index: usize,
    clp_segment_index: usize,
    clp_parameter: f64,
    angle_history: Vec<f64>,
    angle: f64,
    interp: Interpolation,
    output: AdaptiveOutput,
    last_expand_tool_dir: PointD,
}

type EngagePoint = (Point64, PointD, TPaths);

impl Adaptive2d {
    fn iterate_next_step(
        &self,
        st: &mut PolyNode,
        tool_pos: &Point64,
        tool_dir: &PointD,
        _warn_rotate: bool,
    ) -> IterateNextStepOutput {
        let msc = Self::MIN_STEP_CLIPPER;
        let trs = self.tool_radius_scaled;
        let mut out = IterateNextStepOutput {
            iteration_angle: None,
            too_many_iterations: false,
            failed: false,
            area: 0.0,
            error_fraction: 0.0,
            new_tool_pos: p64(0, 0),
            new_tool_dir: pd(0.0, 0.0),
        };

        let distance_to_boundary = distance_point_to_paths_sqrd(
            &st.tool_bound_paths,
            tool_pos,
            &mut st.clp,
            &mut st.clp_path_index,
            &mut st.clp_segment_index,
            &mut st.clp_parameter,
        )
        .sqrt();
        let boundary_dir = get_path_direction_v(
            &st.tool_bound_paths[st.clp_path_index],
            st.clp_segment_index,
        );

        let distance_to_engage = distance_sqrd(tool_pos, &st.entry_point).sqrt();

        let target_area_pd = self.optimal_cut_area_pd;

        // set the step size: 1x to 8x base size
        let slow_down_distance = cmax(trs as f64 / 4.0, msc * 8.0);
        if distance_to_boundary < slow_down_distance || distance_to_engage < slow_down_distance {
            st.step_scaled = msc as i64;
        } else if st.angle.abs() > NTOL {
            st.step_scaled = (msc / st.angle.abs()) as i64;
        } else {
            st.step_scaled = (msc * 8.0) as i64;
        }

        // clamp the step size - for stability
        let cap = (trs / 4).min((msc * 8.0) as i64);
        if st.step_scaled > cap {
            st.step_scaled = cap;
        }
        if (st.step_scaled as f64) < msc {
            st.step_scaled = msc as i64;
        }

        //*****************************
        // ANGLE vs AREA ITERATIONS
        //*****************************
        let predicted_angle = average_dv(&st.angle_history);
        let max_error = Self::AREA_ERROR_FACTOR * self.optimal_cut_area_pd;
        let mut error_fraction = 1.0;
        let mut area = 0.0;
        let mut is_conventional = false;
        const CONVENTIONAL_CUTOFF: f64 = 0.51; // allow some room for rounding, but otherwise < 50%
        let mut area_pd = 0.0;
        st.interp.clear();
        /******************************/
        let mut point_not_interp = false;
        let mut found_area = false;
        let mut new_tool_pos = p64(0, 0);
        let mut new_tool_dir = pd(0.0, 0.0);
        let mut iteration = 0;
        while iteration < Self::MAX_ITERATIONS {
            // `continue` in the C++ for-loop still runs iteration++: done at the loop end
            // and before every `continue` below.
            if iteration == 0 {
                st.angle = predicted_angle;
                point_not_interp = true;
            } else if iteration == 1 {
                st.angle = Interpolation::MIN_ANGLE; // max engage
                point_not_interp = true;
            } else if iteration == 2 {
                if st.interp.both_sides() {
                    st.angle = st.interp.interpolate_angle();
                    point_not_interp = false;
                } else {
                    st.angle = Interpolation::MAX_ANGLE; // min engage
                    point_not_interp = true;
                }
            } else if iteration == 3 && !found_area {
                // Expand cleared area
                st.cleared.expand_cleared(&st.to_clear_path);
                st.to_clear_path.clear();
                st.last_expand_tool_dir = *tool_dir;

                // Find nearby uncleared area in the forward direction
                let mut cleared_area: Paths64 = st.cleared.get_cleared().clone();

                // 1.5 > sqrt(2) for the constructed triangle to contain possible steps
                let dist = (st.step_scaled + trs) as f64 * 1.5;
                let left_angle = rotate(tool_dir, -PI / 4.0);
                let right_angle = rotate(tool_dir, PI / 4.0);
                let triangle: Path64 = vec![
                    *tool_pos,
                    p64(
                        (tool_pos.x as f64 + right_angle.x * dist) as i64,
                        (tool_pos.y as f64 + right_angle.y * dist) as i64,
                    ),
                    p64(
                        (tool_pos.x as f64 + left_angle.x * dist) as i64,
                        (tool_pos.y as f64 + left_angle.y * dist) as i64,
                    ),
                ];

                cleared_area = difference(&vec![triangle], &cleared_area, FillRule::EvenOdd);

                if cleared_area.is_empty() {
                    iteration += 1;
                    continue;
                }

                // Find the closest point on the boundary, and try stepping towards it
                distance_point_to_paths_sqrd(
                    &cleared_area,
                    tool_pos,
                    &mut st.clp,
                    &mut st.clp_path_index,
                    &mut st.clp_segment_index,
                    &mut st.clp_parameter,
                );
                let dy = (st.clp.y - tool_pos.y) as f64;
                let dx = (st.clp.x - tool_pos.x) as f64;
                let len = (dx * dx + dy * dy).sqrt();
                st.angle = chipwise_trig::asin((dy * tool_dir.x - dx * tool_dir.y) / len);
            } else if !found_area {
                // if the previous iteration didn't cut area then nothing will; exit early
                st.angle = 0.0;
                area = 0.0;
                area_pd = 0.0;
                break;
            } else {
                st.angle = st.interp.interpolate_angle();
                point_not_interp = false;
            }
            st.angle = st.interp.clamp_angle(st.angle);

            new_tool_dir = rotate(tool_dir, st.angle);
            new_tool_pos = p64(
                (tool_pos.x as f64 + new_tool_dir.x * st.step_scaled as f64) as i64,
                (tool_pos.y as f64 + new_tool_dir.y * st.step_scaled as f64) as i64,
            );

            // Skip iteration if this Point64 has already been processed
            let mut int_repeat = false;
            if let Some(mn) = st.interp.m_min {
                if new_tool_pos == mn.angle.1 {
                    st.interp.m_min = Some(InterpItem {
                        angle: (st.angle, new_tool_pos),
                        error: mn.error,
                        is_conventional: mn.is_conventional,
                    });
                    int_repeat = true;
                }
            }
            if let Some(mx) = st.interp.m_max {
                if new_tool_pos == mx.angle.1 {
                    st.interp.m_max = Some(InterpItem {
                        angle: (st.angle, new_tool_pos),
                        error: mx.error,
                        is_conventional: mx.is_conventional,
                    });
                    int_repeat = true;
                }
            }

            if int_repeat {
                if let (Some(mn), Some(mx)) = (st.interp.m_min, st.interp.m_max) {
                    if (mn.angle.1.x - mx.angle.1.x).abs() <= 1
                        && (mn.angle.1.y - mx.angle.1.y).abs() <= 1
                    {
                        if point_not_interp {
                            // if this happens while testing min/max of the range it doesn't
                            // mean anything; only exit early if interpolation is down to
                            // adjacent integers
                            iteration += 1;
                            continue;
                        }
                        // exit early, selecting the better of the two adjacent integers
                        let error;
                        if mn.is_conventional ^ mx.is_conventional {
                            if !mn.is_conventional {
                                new_tool_dir = rotate(tool_dir, mn.angle.0);
                                new_tool_pos = mn.angle.1;
                                error = mn.error;
                                is_conventional = mn.is_conventional;
                            } else {
                                new_tool_dir = rotate(tool_dir, mx.angle.0);
                                new_tool_pos = mx.angle.1;
                                error = mx.error;
                                is_conventional = mx.is_conventional;
                            }
                        } else if mn.error.abs() < mx.error.abs() {
                            new_tool_dir = rotate(tool_dir, mn.angle.0);
                            new_tool_pos = mn.angle.1;
                            error = mn.error;
                            is_conventional = mn.is_conventional;
                        } else {
                            new_tool_dir = rotate(tool_dir, mx.angle.0);
                            new_tool_pos = mx.angle.1;
                            error = mx.error;
                            is_conventional = mx.is_conventional;
                        }
                        area_pd = error + target_area_pd;
                        area = area_pd * st.step_scaled as f64;
                        out.iteration_angle = Some(st.angle);
                        break;
                    }
                }
                iteration += 1;
                continue;
            }

            let ca_ret = self.calc_cut_area(*tool_pos, new_tool_pos, &mut st.cleared);
            area = ca_ret.0;
            let conventional_area = ca_ret.1;
            let fraction_conventional = if area == 0.0 {
                0.0
            } else {
                conventional_area / area
            };
            is_conventional = fraction_conventional >= CONVENTIONAL_CUTOFF;
            if area > 0.0 {
                found_area = true;
            }

            area_pd = area / st.step_scaled as f64; // area per distance
            let error = area_pd - target_area_pd;
            error_fraction = (error / self.optimal_cut_area_pd).abs();
            st.interp.add_point(
                error,
                (st.angle, new_tool_pos),
                point_not_interp,
                is_conventional,
            );
            if error.abs() < max_error && !is_conventional {
                out.iteration_angle = Some(st.angle);
                break;
            }
            if iteration == Self::MAX_ITERATIONS - 1 {
                out.too_many_iterations = true;
            }
            iteration += 1;
        }

        let mut recalc_area = false;

        if area > 0.0 {
            //**********************************************
            // CHECK AND RECORD NEW TOOL POS
            //**********************************************
            let mut rotate_step: i64 = 0;
            let rotate_increment;
            {
                let boundary_angle = chipwise_trig::atan2(boundary_dir.y, boundary_dir.x);
                let tool_angle = chipwise_trig::atan2(new_tool_dir.y, new_tool_dir.x);
                let mut delta = boundary_angle - tool_angle;
                if delta > PI {
                    delta -= 2.0 * PI;
                }
                if delta < -PI {
                    delta += 2.0 * PI;
                }
                rotate_increment = (if delta > 0.0 { 1.0 } else { -1.0 }) * PI / 90.0;
            }
            while !is_point_within_cut_region(&st.tool_bound_paths, &new_tool_pos)
                && rotate_step < 180
            {
                rotate_step += 1;
                // if new tool pos. outside boundary rotate until back in
                recalc_area = true;
                new_tool_dir = rotate(&new_tool_dir, rotate_increment);
                new_tool_pos = p64(
                    (tool_pos.x as f64 + new_tool_dir.x * st.step_scaled as f64) as i64,
                    (tool_pos.y as f64 + new_tool_dir.y * st.step_scaled as f64) as i64,
                );
            }
            if rotate_step >= 180 {
                // (UnexpectedRotateIterations is only reported in upstream DEV_MODE builds)
                out.failed = true;
            }

            if recalc_area {
                let ca_ret = self.calc_cut_area(*tool_pos, new_tool_pos, &mut st.cleared);
                area = ca_ret.0;
                area_pd = area / st.step_scaled as f64; // area per distance
                let error = area_pd - target_area_pd;
                error_fraction = (error / self.optimal_cut_area_pd).abs();

                let conventional_area = ca_ret.1;
                let fraction_conventional = if area == 0.0 {
                    0.0
                } else {
                    conventional_area / area
                };
                is_conventional = fraction_conventional >= CONVENTIONAL_CUTOFF;
            }

            // safety condition
            if area > st.step_scaled as f64 * self.optimal_cut_area_pd
                && area_pd > 2.0 * self.optimal_cut_area_pd
            {
                out.failed = true;
            }
        }

        out.area = area;
        out.failed |= is_conventional;
        out.failed |= area < 1.0;
        out.new_tool_pos = new_tool_pos;
        out.new_tool_dir = new_tool_dir;
        out.error_fraction = error_fraction;
        out
    }

    fn init_tool_dir(
        &self,
        st: &mut PolyNode,
        tool_pos: &Point64,
        base_dir: &PointD,
    ) -> Option<PointD> {
        let test_dirs = [
            pd(base_dir.x, base_dir.y),
            pd(-base_dir.y, base_dir.x),
            pd(-base_dir.x, -base_dir.y),
            pd(base_dir.y, -base_dir.x),
        ];
        let mut best_dir: Option<(PointD, f64)> = None;
        let mut all_zero = true;
        for test_dir in &test_dirs {
            let it_result = self.iterate_next_step(st, tool_pos, test_dir, false);
            if it_result.area != 0.0 {
                all_zero = false;
            }
            if !it_result.failed && best_dir.is_none_or(|b| it_result.error_fraction < b.1) {
                best_dir = Some((it_result.new_tool_dir, it_result.error_fraction));
            }
        }

        if let Some(b) = best_dir {
            Some(b.0)
        } else if all_zero {
            let cleared_area: Paths64 = st.cleared.get_cleared().clone();
            let trs = self.tool_radius_scaled;
            if distance_point_to_paths_sqrd(
                &cleared_area,
                tool_pos,
                &mut st.clp,
                &mut st.clp_path_index,
                &mut st.clp_segment_index,
                &mut st.clp_parameter,
            ) < (trs * trs) as f64
            {
                let p2 = compute_2d_polygon_centroid(&cleared_area[st.clp_path_index]);
                return Some(direction_v(tool_pos, &p2));
            }
            None
        } else {
            None
        }
    }

    fn get_engage_point_inner(
        &self,
        st: &mut PolyNode,
        prev_pos: &Option<Point64>,
        engagement_protrusion: i64,
    ) -> Option<EngagePoint> {
        let sf = self.scale_factor as f64;
        let trs = self.tool_radius_scaled;
        // engagePoint, engageDir, heuristicCost
        let mut engage_points: Vec<(Point64, PointD, f64)> = Vec::new();

        let cleared_area: Paths64 = st.cleared.get_cleared().clone();

        // offset inward to find places the tool can start
        let engage_buffer: i64 = 2; // smooths out the integer rounding in the two offsets
        let pre_engage = offset_paths_d(&cleared_area, -((trs + engage_buffer) as f64));

        // offset outward to find places that would protrude outside the cleared area
        let engage_paths =
            offset_paths_d(&pre_engage, (engage_buffer + engagement_protrusion) as f64);

        // clip engage candidates with tool bounds
        for engage_path in &engage_paths {
            // rotate the closed path so it starts with the closest point
            let rotated: Path64 = match prev_pos {
                None => engage_path.clone(),
                Some(pp) => {
                    let mut i_closest: i32 = 0;
                    let mut dsq_closest = DBL_MAX;
                    for (i, q) in engage_path.iter().enumerate() {
                        let dsq = distance_sqrd(pp, q);
                        if dsq < dsq_closest {
                            dsq_closest = dsq;
                            i_closest = i as i32;
                        }
                    }

                    let n = engage_path.len();
                    (0..n)
                        .map(|i| engage_path[(i + i_closest as usize) % n])
                        .collect()
                }
            };

            // clip with tbpMinus instead of toolBoundPaths to ensure that all resulting
            // points are inside toolBoundPaths, and not rounded to an integer coordinate
            // outside of it
            let open_paths = path_intersect_area(&rotated, &st.tbp_minus, true);

            for open in &open_paths {
                let mut added = false;
                let mut d_to_go = 0.0; // first step is 0 -- start point
                let mut seg = 0usize;
                let mut seg_d = 0.0;
                while !added && seg < open.len().wrapping_sub(1) {
                    // step to next point
                    let mut p;
                    let mut seg_dir;
                    loop {
                        let p1 = open[seg];
                        let p2 = open[seg + 1];
                        let seg_len = distance_sqrd(&p1, &p2).sqrt();
                        seg_dir = pd(
                            (p2.x - p1.x) as f64 / seg_len,
                            (p2.y - p1.y) as f64 / seg_len,
                        );
                        if seg_len - seg_d > d_to_go {
                            // interpolate current segment
                            seg_d += d_to_go;
                            d_to_go = 0.0;
                            let interp = seg_d / seg_len;
                            p = p64(
                                (p2.x as f64 * interp + p1.x as f64 * (1.0 - interp)) as i64,
                                (p2.y as f64 * interp + p1.y as f64 * (1.0 - interp)) as i64,
                            );
                        } else {
                            d_to_go -= seg_len - seg_d;
                            seg_d = 0.0;
                            seg += 1;
                            p = p2; // ensures that we try the endpoint too
                        }
                        if !(d_to_go > 0.0 && seg < open.len().wrapping_sub(1)) {
                            break;
                        }
                    }

                    // Attempt to add the point
                    let tool_dir = self.init_tool_dir(st, &p, &seg_dir);
                    if let Some(td) = tool_dir {
                        let cost_mm = match prev_pos {
                            Some(pp) => distance_sqrd(pp, &p).sqrt() / sf,
                            None => 0.0,
                        };
                        engage_points.push((p, td, cost_mm));
                        added = true;
                    }

                    d_to_go = Self::MIN_STEP_CLIPPER; // all subsequent steps are MIN_STEP_CLIPPER
                }
            }
        }

        // sort engagePoints based on connection cost
        cpp_sort(&mut engage_points, |aa, bb| aa.2 < bb.2);

        let mut best_cost = DBL_MAX;
        let mut best_link = TPaths::new();
        let mut best_pos = p64(0, 0);
        let mut best_dir = pd(0.0, 0.0);

        for ep in &engage_points {
            if ep.2 < best_cost {
                let link = self.find_link_path(
                    prev_pos,
                    &ep.0,
                    &ep.1,
                    &mut st.cleared,
                    &st.tool_bound_paths,
                    &mut st.output,
                );
                let Some(link) = link else {
                    continue;
                };

                let mut cost_mm = 0.0;
                let mut prev: Option<DPoint> =
                    prev_pos.map(|pp| (pp.x as f64 / sf, pp.y as f64 / sf));
                for tp in &link {
                    if tp.0 == MotionType::LinkNotClear as i32 {
                        cost_mm += 10000.0; // prioritize links that don't require retraction
                    }
                    for cur in &tp.1 {
                        if let Some(pv) = prev {
                            let dx = cur.0 - pv.0;
                            let dy = cur.1 - pv.1;
                            let dist = (dx * dx + dy * dy).sqrt();
                            cost_mm += dist;
                        }
                        prev = Some(*cur);
                    }
                }

                if cost_mm < best_cost {
                    best_cost = cost_mm;
                    best_link = link;
                    best_pos = ep.0;
                    best_dir = ep.1;
                }
            }
        }

        if best_cost < DBL_MAX {
            Some((best_pos, best_dir, best_link))
        } else {
            None
        }
    }

    fn get_engage_point(
        &self,
        st: &mut PolyNode,
        prev_pos: &Option<Point64>,
    ) -> Option<EngagePoint> {
        let trs = self.tool_radius_scaled as f64;
        let sf = self.scale_factor as f64;
        // Compute how far into the material the first engagement should be
        let target_area = self.optimal_cut_area_pd * Self::MIN_STEP_CLIPPER;
        // Area of a segment of a circle: A = R^2 / 2 * (theta - sin(theta))
        // 2nd order Taylor expansion: A = R^2 / 2 * (theta^3/6) = R^2 * theta^3 / 12
        // Solve for theta: theta = (12 * A / R^2)^(1/3)
        let theta = chipwise_trig::powf(12.0 * target_area / trs / trs, 1.0 / 3.0);
        let protrusion = trs - chipwise_trig::cos(theta / 2.0) * trs;
        let engagement_protrusion = cmin(
            protrusion,
            self.step_over_scaled * Self::FINISHING_THICKNESS_SCALE,
        ) as i64;

        // Get engagement point. First attempt with the desired offsets, then fallback
        let result = self.get_engage_point_inner(st, prev_pos, engagement_protrusion);
        // (upstream: "consider retry at tiny protrusion?" -- not done)

        // update cleared area
        if let Some(r) = &result {
            for link_path in &r.2 {
                if link_path.0 == MotionType::Cutting as i32 {
                    let p: Path64 = link_path
                        .1
                        .iter()
                        .map(|dp| p64((dp.0 * sf) as i64, (dp.1 * sf) as i64))
                        .collect();
                    st.cleared.expand_cleared(&p);
                }
            }
        }

        result
    }

    pub(crate) fn process_poly_node(
        &mut self,
        bound_paths: Paths64,
        tool_bound_paths: Paths64,
        finishing_paths: Paths64,
        initial_cleared_paths: &Paths64,
        progress_callback: &mut dyn FnMut(&TPaths) -> bool,
    ) {
        self.current_region += 1;
        // (upstream prints "** Processing region: N" to stdout)
        let trs = self.tool_radius_scaled;
        let sf = self.scale_factor as f64;
        let msc = Self::MIN_STEP_CLIPPER;

        // node paths are already constrained to tool boundary path for adaptive path before
        // finishing pass
        let mut helix_radius_scaled: i64 = 0;
        let mut progress_paths: TPaths = Vec::with_capacity(10000);

        let mut tool_bound_paths =
            simplify_paths_closed(&tool_bound_paths, CLEAN_POLYGONS_TOLERANCE);
        tool_bound_paths = union1(&tool_bound_paths, FillRule::EvenOdd);
        let mut bound_paths = simplify_paths_closed(&bound_paths, CLEAN_POLYGONS_TOLERANCE);
        bound_paths = union1(&bound_paths, FillRule::EvenOdd);

        // toolBoundPaths shrunk by some buffer room: sqrt(2) allowance each for a difference
        // and an offset
        let mut tbp_minus =
            offset_paths_d(&tool_bound_paths, -(2.0 * std::f64::consts::SQRT_2).ceil());
        tbp_minus = simplify_paths_closed(&tbp_minus, CLEAN_POLYGONS_TOLERANCE);
        tbp_minus = union1(&tbp_minus, FillRule::EvenOdd);

        self.add_paths_to_progress(
            &mut progress_paths,
            &tool_bound_paths,
            MotionType::LinkClear,
        );

        let mut tool_pos = p64(0, 0);
        let mut tool_dir = pd(0.0, 0.0);

        // Initialize cleared area from previously cleared paths
        let mut cleared = ClearedArea::new(trs);
        cleared.set_cleared_paths(initial_cleared_paths);

        self.check_report_progress(&mut progress_paths, true, progress_callback);

        let mut pass_tool_path = Path64::new(); // to store pass toolpath
        let mut gyro: Vec<PointD> = Vec::new(); // used to average tool direction

        let mut bad_engage_count: i64 = 0;

        let mut cleared_before_pass = ClearedArea::new(trs);
        cleared_before_pass.set_cleared_paths(cleared.get_cleared());

        let last_expand_tool_dir = tool_dir;

        let mut st = PolyNode {
            entry_point: p64(0, 0),
            tool_bound_paths,
            tbp_minus,
            cleared,
            step_scaled: msc as i64,
            to_clear_path: Path64::new(),
            clp: p64(0, 0), // to store closest point
            clp_path_index: 0,
            clp_segment_index: 0,
            clp_parameter: 0.0,
            angle_history: Vec::new(),
            angle: PI,
            interp: Interpolation::default(),
            output: AdaptiveOutput {
                clipper_scale: sf,
                ..Default::default()
            },
            last_expand_tool_dir,
        };

        let mut engage_point = self.get_engage_point(&mut st, &None);
        let mut link_path = TPaths::new();
        if let Some(ep) = engage_point {
            tool_pos = ep.0;
            tool_dir = ep.1;
            link_path = ep.2;
            st.entry_point = if !link_path.is_empty() {
                p64(
                    (link_path[0].1[0].0 * sf) as i64,
                    (link_path[0].1[0].1 * sf) as i64,
                )
            } else {
                tool_pos
            };
            st.output.start_point = (st.entry_point.x as f64 / sf, st.entry_point.y as f64 / sf);
        } else {
            // Engagement failed; instead helix down
            let mut entry_point = st.entry_point;
            let found = self.find_entry_point(
                &mut progress_paths,
                &st.tool_bound_paths,
                &bound_paths,
                &mut st.cleared,
                &mut entry_point,
                &mut tool_pos,
                &mut tool_dir,
                &mut helix_radius_scaled,
                &mut st.output,
            );
            st.entry_point = entry_point;
            if !found {
                self.results.push(st.output);
                return;
            }
            st.output.start_point = (tool_pos.x as f64 / sf, tool_pos.y as f64 / sf);
        }

        st.output.return_motion_type = 0;
        st.output.helix_center_point = (st.entry_point.x as f64 / sf, st.entry_point.y as f64 / sf);

        //*******************************
        // LOOP - PASSES
        //*******************************
        let mut pass: i64 = 0;
        while pass < Self::PASSES_LIMIT {
            pass += 1;
            if self.stop_processing {
                break;
            }

            pass_tool_path.clear();
            st.to_clear_path.clear();
            st.angle_history.clear();
            st.angle_history.push(0.0);

            // include linking path in cleared area
            for lp in &link_path {
                if lp.0 == MotionType::Cutting as i32 || lp.0 == MotionType::LinkClear as i32 {
                    let scaled_p: Path64 =
                        lp.1.iter()
                            .map(|p| p64((p.0 * sf) as i64, (p.1 * sf) as i64))
                            .collect();
                    st.cleared.expand_cleared(&scaled_p);
                }
            }

            // append a new path to progress info paths
            if progress_paths.is_empty() || !progress_paths.last().unwrap().1.is_empty() {
                // append new path if previous not empty
                progress_paths.push(TPath::default());
            }

            st.angle = PI / 4.0; // initial pass angle
            // init gyro
            gyro.clear();
            for _ in 0..Self::DIRECTION_SMOOTHING_BUFLEN {
                gyro.push(tool_dir);
            }

            //*******************************
            // LOOP - POINTS
            //*******************************
            let mut point_index: i64 = 0;
            while point_index < Self::POINTS_PER_PASS_LIMIT {
                point_index += 1;
                if self.stop_processing {
                    break;
                }

                average_direction(&gyro, &mut tool_dir);

                let it_result = self.iterate_next_step(&mut st, &tool_pos, &tool_dir, true);

                if !it_result.failed {
                    // cut is ok - record it
                    if let Some(a) = it_result.iteration_angle {
                        st.angle_history.push(a);
                        if st.angle_history.len() > Self::ANGLE_HISTORY_POINTS {
                            st.angle_history.remove(0);
                        }
                    }

                    // if the path has changed direction by more than 45 degrees then we need
                    // to update cleared paths
                    if st.last_expand_tool_dir.x * it_result.new_tool_dir.x
                        + st.last_expand_tool_dir.y * it_result.new_tool_dir.y
                        < chipwise_trig::cos(PI / 4.0)
                    {
                        st.cleared.expand_cleared(&st.to_clear_path);
                        st.to_clear_path.clear();
                        st.last_expand_tool_dir = tool_dir;
                    }

                    if st.to_clear_path.is_empty() {
                        st.to_clear_path.push(tool_pos);
                    }
                    st.to_clear_path.push(it_result.new_tool_pos);

                    // append to toolpaths
                    if pass_tool_path.is_empty() {
                        pass_tool_path.push(tool_pos);
                    }
                    pass_tool_path.push(it_result.new_tool_pos);
                    tool_pos = it_result.new_tool_pos;

                    // append to progress info paths
                    if progress_paths.is_empty() {
                        progress_paths.push(TPath::default());
                    }
                    progress_paths.last_mut().unwrap().1.push((
                        it_result.new_tool_pos.x as f64 / sf,
                        it_result.new_tool_pos.y as f64 / sf,
                    ));

                    // append gyro
                    gyro.push(it_result.new_tool_dir);
                    gyro.remove(0);
                    self.check_report_progress(&mut progress_paths, false, progress_callback);
                } else {
                    break;
                }
            } /* end of points loop*/

            if !st.to_clear_path.is_empty() {
                st.cleared.expand_cleared(&st.to_clear_path);
                st.to_clear_path.clear();
            }

            let newly_cleared_areas = difference(
                st.cleared.get_cleared(),
                cleared_before_pass.get_cleared(),
                FillRule::EvenOdd,
            );
            let mut cumulative_cut_area = 0.0;
            for a in &newly_cleared_areas {
                let nesting = get_path_nesting_level(a, &newly_cleared_areas);
                cumulative_cut_area += (if nesting % 2 == 1 { 1.0 } else { -1.0 }) * area(a).abs();
            }

            if cumulative_cut_area >= 1.0 {
                let cleaned = simplify_path64(&pass_tool_path, Self::CLEAN_PATH_TOLERANCE, false);
                let new_pos = self.append_tool_path(
                    &mut st.output,
                    &cleaned,
                    &link_path,
                    &mut st.cleared,
                    &st.tool_bound_paths,
                );
                if let Some((p, d)) = new_pos {
                    tool_pos = p;
                    tool_dir = d;
                }
                self.check_report_progress(&mut progress_paths, false, progress_callback);
                bad_engage_count = 0;
            } else {
                bad_engage_count += 1;
            }

            if bad_engage_count > 10000 {
                st.output.too_many_failed_engagements = true;
                // (upstream prints "Break (next valid engage point not found).")
                break;
            }

            cleared_before_pass.set_cleared_paths(st.cleared.get_cleared());
            engage_point = self.get_engage_point(&mut st, &Some(tool_pos));
            if let Some(ep) = engage_point {
                tool_pos = ep.0;
                tool_dir = ep.1;
                link_path = ep.2;
                st.last_expand_tool_dir = tool_dir;
            } else {
                // check if there are any uncleared area left
                let mut remaining = Paths64::new();
                for p in st.cleared.get_cleared() {
                    if !p.is_empty()
                        && is_point_within_cut_region(&st.tool_bound_paths, &p[0])
                        && distance_point_to_paths_sqrd(
                            &bound_paths,
                            &p[0],
                            &mut st.clp,
                            &mut st.clp_path_index,
                            &mut st.clp_segment_index,
                            &mut st.clp_parameter,
                        ) > (4 * trs * trs) as f64
                    {
                        remaining.push(p.clone());
                    }
                }
                if remaining.is_empty() {
                    // (upstream prints "All cleared.")
                    break;
                }

                st.output.uncleared_area_remains = true;
                // (upstream prints "NO ENGAGEMENTS LEFT BUT NOT ALL CELARED!!!")
                break;
            }
        }

        // sanity check for finishing paths - check the area of finishing cut
        let cleared_locations = offset_paths_d(st.cleared.get_cleared(), (-trs) as f64);

        let tbp_shrink = offset_paths_d(
            &st.tool_bound_paths,
            (-self.step_over_scaled * Self::FINISHING_THICKNESS_SCALE - msc) as i64 as f64,
        );

        let uncut = difference(&tbp_shrink, &cleared_locations, FillRule::EvenOdd);

        if !uncut.is_empty() {
            st.output.failed_to_set_up_finishing_pass = true;
            // (upstream prints a warning about cuts above optimal step-over)
        }

        //**********************************
        //*  FINISHING PASS                *
        //**********************************
        if self.finishing_profile {
            // update tool bound paths to correspond to the finishing paths instead of the
            // interior
            {
                let mut tbp_modified = Paths64::new();
                for fp in &finishing_paths {
                    let offset: i32 = if get_path_nesting_level(fp, &finishing_paths) % 2 == 1 {
                        3
                    } else {
                        -3
                    };
                    let out = offset_path(fp, offset as f64, EndType::Polygon, JoinType::Round);

                    let orientation = is_positive(fp);
                    for mut p in out {
                        if is_positive(&p) != orientation {
                            p.reverse();
                        }
                        tbp_modified.push(p);
                    }
                }

                st.tool_bound_paths = tbp_modified;
            }

            // Split finishingPaths into closed (all Z=1) and open (partial Z=1) paths
            let mut closed_finishing_paths = Paths64::new();
            let mut open_finishing_paths = Paths64::new();

            for p in &finishing_paths {
                // Find starting index: first Z=0, or 0 if none found
                let mut start_idx = 0usize;
                for (i, q) in p.iter().enumerate() {
                    if q.z == 0 {
                        start_idx = i;
                        break;
                    }
                }

                // Loop through path starting at startIdx, collecting Z=1 vertices
                let mut current_path = Path64::new();
                for offset in 0..p.len() {
                    let i = (start_idx + offset) % p.len();
                    let pt = p[i];

                    if pt.z == 1 {
                        // Add Z=1 point to current path
                        current_path.push(pt);
                    } else {
                        // Z=0: if we have accumulated points, save them to open list
                        if !current_path.is_empty() {
                            open_finishing_paths.push(current_path.clone());
                            current_path.clear();
                        }
                    }
                }

                // After loop completes, check what we accumulated
                if current_path.len() == p.len() {
                    // All vertices were Z=1 - add to closed list
                    closed_finishing_paths.push(p.clone());
                } else if !current_path.is_empty() {
                    // Partial Z=1 segment remains - add to open list
                    open_finishing_paths.push(current_path);
                }
            }

            // Create offset version of stock boundary to check if finishing passes are within
            // tool radius
            let stock_expanded_paths = offset_paths_d(&self.stock_input_paths, trs as f64);

            while !self.stop_processing
                && (!closed_finishing_paths.is_empty() || !open_finishing_paths.is_empty())
            {
                let mut fin_shifted_path = Path64::new();
                let is_closed_path = pop_next_finishing_pass(
                    &mut closed_finishing_paths,
                    &mut open_finishing_paths,
                    tool_pos,
                    &mut fin_shifted_path,
                    self.step_over_scaled,
                );

                if fin_shifted_path.is_empty() {
                    continue;
                }
                // skip finishing passes outside the stock boundary that do not cut any stock
                let intersection =
                    path_intersect_area(&fin_shifted_path, &stock_expanded_paths, is_closed_path);
                if intersection.is_empty() {
                    continue;
                }

                let mut tp: TPath = (MotionType::Cutting as i32, Vec::new());
                // show in progress cb
                for pt in &fin_shifted_path {
                    tp.1.push((pt.x as f64 / sf, pt.y as f64 / sf));
                }

                // For closed paths, close the loop by adding the start point at the end
                if is_closed_path && !fin_shifted_path.is_empty() {
                    tp.1.push((
                        fin_shifted_path[0].x as f64 / sf,
                        fin_shifted_path[0].y as f64 / sf,
                    ));
                }
                progress_paths.push(tp);

                // Clean path
                let mut fin_cleaned = simplify_path64(
                    &fin_shifted_path,
                    Self::FINISHING_CLEAN_PATH_TOLERANCE,
                    false,
                );

                // Ensure correct endpoint after cleaning
                let end_point = if is_closed_path {
                    fin_cleaned[0]
                } else {
                    *fin_shifted_path.last().unwrap()
                };
                if *fin_cleaned.last().unwrap() != end_point {
                    // make sure it ends correctly, but don't risk ruining the final direction
                    // by making a very short segment
                    if distance_sqrd(&end_point, fin_cleaned.last().unwrap()).sqrt()
                        < Self::FINISHING_CLEAN_PATH_TOLERANCE
                    {
                        fin_cleaned.pop();
                    }
                    fin_cleaned.push(end_point);
                }

                let link_path = self.find_link_path(
                    &Some(tool_pos),
                    &fin_cleaned[0],
                    &get_path_direction_v(&fin_cleaned, 1),
                    &mut st.cleared,
                    &st.tool_bound_paths,
                    &mut st.output,
                );
                match link_path {
                    None => {
                        st.output.finishing_lead_in_failed = true;
                        // (upstream prints "Failed to generate lead-in for finishing pass")
                    }
                    Some(link_path) => {
                        let new_pos = self.append_tool_path(
                            &mut st.output,
                            &fin_cleaned,
                            &link_path,
                            &mut st.cleared,
                            &st.tool_bound_paths,
                        );
                        if let Some((p, d)) = new_pos {
                            tool_pos = p;
                            tool_dir = d;
                        } else {
                            tool_pos = *fin_cleaned.last().unwrap();
                            tool_dir = get_path_direction_v(&fin_cleaned, fin_cleaned.len() - 1);
                        }

                        st.cleared.expand_cleared(&fin_cleaned);
                        for lp in &link_path {
                            if lp.0 == MotionType::Cutting as i32 {
                                let scaled_p: Path64 =
                                    lp.1.iter()
                                        .map(|p| p64((p.0 * sf) as i64, (p.1 * sf) as i64))
                                        .collect();
                                st.cleared.expand_cleared(&scaled_p);
                            }
                        }
                    }
                }
            }

            let return_path: Path64 = vec![tool_pos, st.entry_point];
            st.output.return_motion_type = if self.is_clear_path(&return_path, &st.cleared, 0.0) {
                MotionType::LinkClear as i32
            } else {
                MotionType::LinkNotClear as i32
            };
        }
        let _ = tool_dir;

        self.check_report_progress(&mut progress_paths, true, progress_callback);

        // Calculate newly cleared area (final - initial)
        // First calculate initial cleared area
        let mut initial_cleared_area = 0.0;
        for path in initial_cleared_paths {
            let nesting = get_path_nesting_level(path, initial_cleared_paths);
            initial_cleared_area += (if nesting % 2 == 1 { 1.0 } else { -1.0 }) * area(path).abs();
        }

        // Then calculate final cleared area
        let cleared_paths = st.cleared.get_cleared();
        let mut final_cleared_area = 0.0;
        for path in cleared_paths {
            let nesting = get_path_nesting_level(path, cleared_paths);
            final_cleared_area += (if nesting % 2 == 1 { 1.0 } else { -1.0 }) * area(path).abs();
        }

        // Convert from scaled units to real units (scaleFactor is applied twice for area)
        // and subtract initial from final to get only newly cleared area
        st.output.cleared_area = (final_cleared_area - initial_cleared_area)
            / (self.scale_factor * self.scale_factor) as f64;

        self.results.push(st.output);
    }
}
