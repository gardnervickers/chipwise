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
// (Adaptive2d::FindEntryPoint, IsClearPath, IsAllowedToCutTrough, ResolveLinkPath,
// MakeLeadPath, FindLinkPath, AppendToolPath, CheckReportProgress, AddPathsToProgress).

use std::f64::consts::PI;

use clipper2_rust::{
    EndType, FillRule, JoinType, Path64, Paths64, Point64, PointD, PointInPolygonResult, area,
    get_bounds_paths,
};

use crate::cleared_area::ClearedArea;
use crate::utils::{
    CLEAN_POLYGONS_TOLERANCE, cmax, cmin, compute_2d_polygon_centroid, connect_paths, difference,
    direction_v, distance_point_to_paths_sqrd, distance_sqrd, get_path_direction_v,
    get_path_nesting_level, intersect, intersection_point, is_point_within_cut_region, normalize_v,
    offset_path, offset_paths, offset_paths_d, p64, p64r, path_length, pd, pip, rotate,
    simplify_paths_closed, smooth_paths,
};
use crate::{Adaptive2d, AdaptiveOutput, CLOCKS_PER_SEC, DPoint, MotionType, NTOL, TPath, TPaths};

impl Adaptive2d {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn find_entry_point(
        &self,
        progress_paths: &mut TPaths,
        tool_bound_paths: &Paths64,
        bound_paths: &Paths64,
        cleared_area: &mut ClearedArea, /*output-initial cleared area by helix*/
        entry_point: &mut Point64,      /*output*/
        tool_pos: &mut Point64,
        tool_dir: &mut PointD,
        helix_radius_scaled: &mut i64,
        adaptive_output: &mut AdaptiveOutput,
    ) -> bool {
        let mut inc_offset: Paths64;
        let mut last_valid_offset = Paths64::new();
        let mut found = false;
        let mut cleared_paths = Paths64::new();

        let mut check_paths = difference(
            tool_bound_paths,
            cleared_area.get_cleared(),
            FillRule::EvenOdd,
        );

        for _iter in 0..10 {
            let step = Self::MIN_STEP_CLIPPER;
            let mut current_delta = -1.0;
            inc_offset = offset_paths(
                &check_paths,
                current_delta,
                EndType::Polygon,
                JoinType::Square,
            );
            while !inc_offset.is_empty() {
                inc_offset = offset_paths(
                    &check_paths,
                    current_delta,
                    EndType::Polygon,
                    JoinType::Square,
                );
                if !inc_offset.is_empty() {
                    last_valid_offset = inc_offset.clone();
                }
                current_delta -= step;
            }
            for p in &last_valid_offset {
                if !p.is_empty() {
                    *entry_point = compute_2d_polygon_centroid(p);
                    found = true;
                    break;
                }
            }
            // check if the start point is in any of the holes
            // this may happen in case when toolBoundPaths are symmetric (boundary + holes)
            // we need to break simetry and try again
            for (j, cp) in check_paths.iter().enumerate() {
                let r = pip(*entry_point, cp);
                if (j == 0 && r == PointInPolygonResult::IsOutside)
                    || (j > 0 && r != PointInPolygonResult::IsOutside)
                {
                    found = false;
                    break;
                }
            }
            // check if helix fits
            let ep = *entry_point;
            let trs = self.tool_radius_scaled;
            let mut check_helix_fit = |test_helix_radius_scaled: i64| -> bool {
                let p1: Path64 = vec![ep];
                cleared_paths = offset_path(
                    &p1,
                    (test_helix_radius_scaled + trs) as f64,
                    EndType::Round,
                    JoinType::Round,
                );
                cleared_paths = simplify_paths_closed(&cleared_paths, CLEAN_POLYGONS_TOLERANCE);
                // we got first cleared area - check if it is crossing boundary
                let crossing = difference(&cleared_paths, bound_paths, FillRule::EvenOdd);
                crossing.is_empty()
            };

            if found {
                // check that helix fits, and make initial polygon cleared by helix ramp
                if !check_helix_fit(self.helix_ramp_min_radius_scaled) {
                    // min-size helix does not fit
                    found = false;
                } else {
                    // find the largest helix that fits
                    // minSize = largest known fit; maxSize = largest possible fit
                    let mut min_size = self.helix_ramp_min_radius_scaled;
                    let mut max_size = self.helix_ramp_max_radius_scaled;
                    while min_size < max_size {
                        let test_size = (min_size + max_size + 1) / 2; // always testSize > minSize
                        if check_helix_fit(test_size) {
                            min_size = test_size;
                        } else {
                            max_size = test_size - 1; // always maxSize >= minSize
                        }
                    }
                    *helix_radius_scaled = min_size;
                    check_helix_fit(*helix_radius_scaled); // set clearedPaths for final size
                    cleared_area.add_cleared_paths(&cleared_paths);
                }
            }

            if !found {
                // break simetry and try again
                let bounds = get_bounds_paths(&check_paths);
                let rect: Path64 = vec![
                    p64(bounds.left, bounds.bottom),
                    p64(bounds.left, (bounds.top + bounds.bottom) / 2),
                    p64(
                        (bounds.left + bounds.right) / 2,
                        (bounds.top + bounds.bottom) / 2,
                    ),
                    p64((bounds.left + bounds.right) / 2, bounds.bottom),
                ];
                check_paths = intersect(&vec![rect], &check_paths, FillRule::EvenOdd);
            }
            if found {
                break;
            }
        }

        if !found {
            adaptive_output.start_point_not_found = true;
            // (upstream prints "Start point not found!" to stderr)
        }
        if found {
            // visualize/progress for helix
            let hp: Path64 = vec![*entry_point];
            let hps = offset_path(
                &hp,
                *helix_radius_scaled as f64,
                EndType::Round,
                JoinType::Round,
            );
            self.add_paths_to_progress(progress_paths, &hps, MotionType::Cutting);

            *tool_pos = p64(entry_point.x, entry_point.y - *helix_radius_scaled);
            *tool_dir = pd(1.0, 0.0);
        }
        found
    }

    //************************************************************
    //  IsClearPath - returns true if path is clear from obstacles
    //***********************************************************
    /// `safetyClearance` defaults to 0 upstream.
    pub(crate) fn is_clear_path(
        &self,
        tp: &Path64,
        cleared: &ClearedArea,
        safety_clearance: f64,
    ) -> bool {
        let tool_shape = offset_path(
            tp,
            self.tool_radius_scaled as f64 + safety_clearance,
            EndType::Round,
            JoinType::Round,
        );
        let crossing = difference(&tool_shape, cleared.get_cleared(), FillRule::EvenOdd);
        let mut collision_area = 0.0;
        for p in &crossing {
            collision_area += area(p).abs();
        }
        collision_area < 1.0
    }

    /// `areaFactor` defaults to 1.5 and `skipBoundsCheck` to false upstream.
    pub(crate) fn is_allowed_to_cut_trough(
        &self,
        p1: &Point64,
        p2: &Point64,
        cleared: &mut ClearedArea,
        tool_bound_paths: &Paths64,
        mut area_factor: f64,
        skip_bounds_check: bool,
    ) -> bool {
        if !skip_bounds_check && !is_point_within_cut_region(tool_bound_paths, p2) {
            // last point outside boundary - its not clear to cut
            return false;
        } else if !skip_bounds_check && !is_point_within_cut_region(tool_bound_paths, p1) {
            // first point outside boundary - its not clear to cut
            return false;
        } else {
            let distance = distance_sqrd(p1, p2).sqrt();
            let mut step_size = cmin(0.5 * self.step_over_scaled, 8.0 * Self::MIN_STEP_CLIPPER);
            if distance < step_size / 2.0 {
                // not significant cut
                return true;
            }
            if distance < step_size {
                // adjust for numeric instability with small distances
                area_factor *= 2.0;
            }

            let mut tool_pos1 = *p1;
            let steps = (distance / step_size) as i64 + 1;
            step_size = distance / steps as f64;
            for i in 1..=steps {
                let p = i as f64 / steps as f64;
                let tool_pos2 = p64(
                    (p1.x as f64 + (p2.x - p1.x) as f64 * p) as i64,
                    (p1.y as f64 + (p2.y - p1.y) as f64 * p) as i64,
                );
                let area = self.calc_cut_area(tool_pos1, tool_pos2, cleared).0;
                // if we are cutting above optimal -> not clear to cut
                if area > area_factor * step_size * self.optimal_cut_area_pd {
                    return false;
                }
                // if tool is outside boundary -> its not clear to cut
                if !skip_bounds_check && !is_point_within_cut_region(tool_bound_paths, &tool_pos2) {
                    return false;
                }
                tool_pos1 = tool_pos2;
            }
        }
        true
    }

    pub(crate) fn resolve_link_path(
        &self,
        start_point: &Point64,
        end_point: &Point64,
        cleared_area: &ClearedArea,
        output: &mut Path64,
    ) -> bool {
        let mut queue: Vec<(Point64, Point64)> = vec![(*start_point, *end_point)];
        let mut check_path = Path64::new();
        let mut total_length = 0.0;
        let direct_distance = distance_sqrd(start_point, end_point).sqrt();
        let mut link_paths = Paths64::new();

        let sf = self.scale_factor as f64;
        let mut scan_step = 2.0 * Self::MIN_STEP_CLIPPER;
        if scan_step > sf * 0.1 {
            scan_step = sf * 0.1;
        }
        if scan_step < sf * 0.01 {
            scan_step = sf * 0.01;
        }
        let limit: i64 = 10000;

        let mut clearance = self.step_over_scaled;
        let mut off_clearance = 2.0 * self.step_over_scaled;
        if off_clearance > direct_distance / 2.0 {
            off_clearance = direct_distance / 2.0;
            clearance = 0.0;
        }

        let mut cnt: i64 = 0;

        // to hold CLP results
        let mut clp = p64(0, 0);
        let mut pindex = 0usize;
        let mut sindex = 0usize;
        let mut par = 0.0;

        // put a time limit on the resolving the link path
        let time_limit =
            (cmax(self.keep_tool_down_dist_ratio, 3.0) * CLOCKS_PER_SEC as f64 / 6.0) as i64;

        let time_out = crate::clock::clock() + time_limit;

        while let Some(point_pair) = queue.pop() {
            if self.stop_processing {
                return false;
            }
            if crate::clock::clock() > time_out {
                // (upstream prints "Unable to resolve tool down linking path (limit reached).")
                return false;
            }

            cnt += 1;
            if cnt > limit {
                // (upstream prints the points-limit message)
                return false;
            }

            // check for self intersections - if found discard the link path
            for lp in &link_paths {
                let front = lp[0];
                let back = *lp.last().unwrap();
                if front != point_pair.0
                    && back != point_pair.0
                    && front != point_pair.1
                    && back != point_pair.1
                    && intersection_point(&front, &back, &point_pair.0, &point_pair.1, &mut clp)
                {
                    // (upstream prints "...(self-intersects).")
                    return false;
                }
            }

            let direction = direction_v(&point_pair.0, &point_pair.1);
            check_path.clear();
            if point_pair.0 == *start_point {
                check_path.push(p64r(
                    point_pair.0.x as f64 + off_clearance * direction.x,
                    point_pair.0.y as f64 + off_clearance * direction.y,
                ));
            } else {
                check_path.push(point_pair.0);
            }
            if point_pair.1 == *end_point {
                check_path.push(p64r(
                    point_pair.1.x as f64 - off_clearance * direction.x,
                    point_pair.1.y as f64 - off_clearance * direction.y,
                ));
            } else {
                check_path.push(point_pair.1);
            }

            if self.is_clear_path(&check_path, cleared_area, clearance) {
                total_length += distance_sqrd(&point_pair.0, &point_pair.1).sqrt();
                if total_length > self.keep_tool_down_dist_ratio * direct_distance {
                    return false;
                }
                link_paths.push(vec![point_pair.0, point_pair.1]);
            } else {
                if distance_sqrd(&point_pair.0, &point_pair.1).sqrt() < 4.0 {
                    // segment became too short but still not clear
                    return false;
                }
                let p_dir = pd(-direction.y, direction.x);
                // find mid point
                let mid_point = p64r(
                    0.5 * (point_pair.0.x + point_pair.1.x) as f64,
                    0.5 * (point_pair.0.y + point_pair.1.y) as f64,
                );
                let mut i: i64 = 1;
                loop {
                    if self.stop_processing {
                        return false;
                    }
                    let offset = i as f64 * scan_step;
                    let mut check_point1 = p64r(
                        mid_point.x as f64 + offset * p_dir.x,
                        mid_point.y as f64 + offset * p_dir.y,
                    );
                    let mut check_point2 = p64r(
                        mid_point.x as f64 - offset * p_dir.x,
                        mid_point.y as f64 - offset * p_dir.y,
                    );

                    let d1 = distance_point_to_paths_sqrd(
                        cleared_area.get_cleared(),
                        &check_point1,
                        &mut clp,
                        &mut pindex,
                        &mut sindex,
                        &mut par,
                    );
                    let d2 = distance_point_to_paths_sqrd(
                        cleared_area.get_cleared(),
                        &check_point2,
                        &mut clp,
                        &mut pindex,
                        &mut sindex,
                        &mut par,
                    );
                    if d1 < d2 {
                        // exchange points
                        std::mem::swap(&mut check_point1, &mut check_point2);
                    }

                    check_path.clear();
                    check_path.push(check_point1);
                    if self.is_clear_path(&check_path, cleared_area, clearance + 1.0) {
                        // check if point clear
                        queue.push((point_pair.0, check_point1));
                        queue.push((check_point1, point_pair.1));
                        break;
                    } else {
                        // check the other side
                        check_path.clear();
                        check_path.push(check_point2);
                        if self.is_clear_path(&check_path, cleared_area, clearance + 1.0) {
                            queue.push((point_pair.0, check_point2));
                            queue.push((check_point2, point_pair.1));
                            break;
                        }
                    }
                    if offset > self.keep_tool_down_dist_ratio * direct_distance {
                        return false; // can't find keep tool down link
                    }
                    i += 1;
                }
            }
        }
        if link_paths.is_empty() {
            return false;
        }
        let tmp = link_paths.clone();
        connect_paths(tmp, &mut link_paths);
        *output = link_paths[0].clone();
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn make_lead_path(
        &self,
        lead_in: bool,
        start_point: &Point64,
        start_dir: &PointD,
        mut beacon_point: Point64,
        cleared_area_original: &ClearedArea,
        tool_bound_paths: &Paths64,
        output: &mut Path64,
        adaptive_output: &mut AdaptiveOutput,
    ) -> bool {
        output.push(*start_point);
        let step_size = cmin(
            Self::MIN_STEP_CLIPPER * 8.0,
            0.2 * self.step_over_scaled + 1.0,
        );
        let trs = self.tool_radius_scaled;

        // make a copy of clearedArea to update as the path progresses (for lead out only)
        let mut cleared_area = ClearedArea::new(trs);
        cleared_area.set_cleared_paths(cleared_area_original.get_cleared());

        // compute acceptable tool end locations
        let mut cleared = offset_paths_d(cleared_area.get_cleared(), -(trs as f64 + step_size));

        // move the beacon to an acceptable location if necessary
        if cleared.is_empty() {
            return false;
        }

        if get_path_nesting_level(&vec![beacon_point], &cleared) % 2 == 0 {
            let mut clp = p64(0, 0); // to store closest point
            let mut clp_path_index = 0usize;
            let mut clp_segment_index = 0usize;
            let mut clp_parameter = 0.0;
            distance_point_to_paths_sqrd(
                &cleared,
                &beacon_point,
                &mut clp,
                &mut clp_path_index,
                &mut clp_segment_index,
                &mut clp_parameter,
            );
            beacon_point = clp;
        }

        let mut current_point = *start_point;
        let mut target_dir: PointD;

        let distance_to_beacon = distance_sqrd(start_point, &beacon_point).sqrt();
        let min_exit_length = cmin(
            trs as f64 / 5.0,
            cmin(self.step_over_scaled, distance_to_beacon / 2.0),
        );
        let max_length = cmax(distance_to_beacon * 2.0, step_size * 10.0);
        let mut cleared_start_len: Option<f64> = None;
        let mut next_dir = *start_dir;
        let mut next_point = p64r(
            current_point.x as f64 + next_dir.x * step_size,
            current_point.y as f64 + next_dir.y * step_size,
        );
        let mut check_path = Path64::new();
        let adapt_factor = 0.4;
        let alfa = PI / 64.0;
        let mut path_len = 0.0;
        check_path.push(current_point);
        for _i in 0..10000 {
            if self.is_allowed_to_cut_trough(
                &current_point,
                &next_point,
                &mut cleared_area,
                tool_bound_paths,
                1.5,
                false,
            ) {
                if !lead_in {
                    // For lead out paths, update/recompute the cleared area
                    check_path.push(next_point);
                    cleared_area.expand_cleared(&check_path);
                    check_path.clear();
                    check_path.push(next_point);

                    cleared = offset_paths_d(cleared_area.get_cleared(), -(trs as f64 + step_size));
                }

                output.push(next_point);
                current_point = next_point;
                path_len += step_size;
                target_dir = direction_v(&current_point, &beacon_point);
                next_dir = pd(
                    next_dir.x + adapt_factor * target_dir.x,
                    next_dir.y + adapt_factor * target_dir.y,
                );
                normalize_v(&mut next_dir);

                // check if cleared
                if get_path_nesting_level(&vec![current_point], &cleared) % 2 == 1 {
                    if cleared_start_len.is_none() {
                        cleared_start_len = Some(path_len);
                    }

                    // if the path is long enough, exit with success
                    if path_len > min_exit_length
                        && path_len - cleared_start_len.unwrap() > Self::MIN_STEP_CLIPPER
                    {
                        return true;
                    }
                } else {
                    cleared_start_len = None;
                }

                // if traveled too far without getting to a clear area, exit with failure
                if path_len > max_length {
                    if get_path_nesting_level(&vec![current_point], cleared_area.get_cleared()) % 2
                        == 1
                    {
                        return true;
                    } else {
                        adaptive_output.lead_path_failed = true;
                        // (upstream prints "MakeLeadPath failed: overtravel ...")
                        return false;
                    }
                }
            } else {
                next_dir = rotate(&next_dir, if lead_in { -alfa } else { alfa });
            }
            next_point = p64r(
                current_point.x as f64 + next_dir.x * step_size,
                current_point.y as f64 + next_dir.y * step_size,
            );
        }

        false
    }

    pub(crate) fn find_link_path(
        &self,
        prev_point: &Option<Point64>,
        path_start: &Point64,
        path_dir: &PointD,
        cleared: &mut ClearedArea,
        tool_bound_paths: &Paths64,
        adaptive_output: &mut AdaptiveOutput,
    ) -> Option<TPaths> {
        let mut result = TPaths::new();
        let sf = self.scale_factor as f64;

        let end_point = *path_start;

        // if the link distance is very short, no special linking is required
        let link_distance = match prev_point {
            Some(pp) => distance_sqrd(pp, &end_point).sqrt(),
            None => self.step_over_scaled,
        };
        if link_distance >= NTOL {
            let mut clp_path_index = 0usize;
            let mut clp_segment_index = 0usize;
            let mut clp_parameter = 0.0;
            let mut clp = p64(0, 0);

            let beacon_offset = cmax(
                cmin(self.step_over_scaled, link_distance / 2.0) * 1.5,
                8.0 * Self::MIN_STEP_CLIPPER,
            );

            // plan the lead in, as a reverse-direction lead out
            let e_dist_to_bounds = distance_point_to_paths_sqrd(
                tool_bound_paths,
                &end_point,
                &mut clp,
                &mut clp_path_index,
                &mut clp_segment_index,
                &mut clp_parameter,
            );

            let rev_end_dir = pd(-path_dir.x, -path_dir.y);

            let mut end_boundary_dir =
                get_path_direction_v(&tool_bound_paths[clp_path_index], clp_segment_index);
            if e_dist_to_bounds > beacon_offset {
                end_boundary_dir = *path_dir; // if boundary is far away, use beacon to leave the path
            }
            let mut end_beacon_dir = pd(
                rev_end_dir.x - end_boundary_dir.y,
                rev_end_dir.y + end_boundary_dir.x,
            );
            normalize_v(&mut end_beacon_dir);

            let end_beacon = p64r(
                end_point.x as f64 + beacon_offset * end_beacon_dir.x,
                end_point.y as f64 + beacon_offset * end_beacon_dir.y,
            );

            let mut lead_in_path = Path64::new();
            let lead_in_ok = self.make_lead_path(
                true,
                &end_point,
                &rev_end_dir,
                end_beacon,
                cleared,
                tool_bound_paths,
                &mut lead_in_path,
                adaptive_output,
            );
            lead_in_path.reverse();

            if !lead_in_ok {
                return None;
            }

            // Compute linking path
            let mut link_path = Path64::new();
            let mut link_type = MotionType::Cutting;

            if let Some(prev) = prev_point {
                if self.resolve_link_path(prev, &lead_in_path[0], cleared, &mut link_path) {
                    link_type = MotionType::LinkClear;
                    let mut remaining_lead_in_extension = self.step_over_scaled / 2.0;
                    while link_path.len() >= 2 && remaining_lead_in_extension > NTOL {
                        let p1 = link_path[link_path.len() - 2];
                        let p2 = link_path[link_path.len() - 1];
                        let l = distance_sqrd(&p1, &p2).sqrt();
                        if l >= remaining_lead_in_extension {
                            let split_point = p64r(
                                p1.x as f64
                                    + (p2.x - p1.x) as f64 * (l - remaining_lead_in_extension) / l,
                                p1.y as f64
                                    + (p2.y - p1.y) as f64 * (l - remaining_lead_in_extension) / l,
                            );
                            link_path.pop();
                            link_path.push(split_point);
                            lead_in_path.insert(0, split_point);
                            remaining_lead_in_extension = 0.0;
                            let check_path: Path64 = vec![p2, split_point];
                            if !self.is_clear_path(&check_path, cleared, 0.0) {
                                remaining_lead_in_extension = self.step_over_scaled / 2.0;
                            }
                        } else {
                            link_path.pop();
                            lead_in_path.insert(0, p1);
                            remaining_lead_in_extension -= l;
                            if remaining_lead_in_extension < NTOL {
                                let check_path: Path64 = vec![p2, p1];
                                if !self.is_clear_path(&check_path, cleared, 0.0) {
                                    remaining_lead_in_extension = self.step_over_scaled / 2.0;
                                }
                            }
                        }
                    }
                } else {
                    link_type = MotionType::LinkNotClear;
                    let front = lead_in_path[0];
                    let dist = distance_sqrd(prev, &front).sqrt();
                    if dist < 2.0 * self.step_over_scaled
                        && self.is_allowed_to_cut_trough(
                            &p64r(
                                prev.x as f64 + (front.x - prev.x) as f64 / dist,
                                prev.y as f64 + (front.y - prev.y) as f64 / dist,
                            ),
                            &p64r(
                                front.x as f64 - (front.x - prev.x) as f64 / dist,
                                front.y as f64 - (front.y - prev.y) as f64 / dist,
                            ),
                            cleared,
                            tool_bound_paths,
                            1.5,
                            false,
                        )
                    {
                        link_type = MotionType::Cutting;
                    }
                    // add direct linking move at clear height

                    link_path.clear();
                    link_path.push(*prev);
                    link_path.push(front);
                }
            }

            /* paths smoothing*/
            let mut link_paths: Paths64 = vec![link_path, lead_in_path];

            if link_type == MotionType::LinkClear {
                smooth_paths(&mut link_paths, 0.1 * self.step_over_scaled, 1, 4);
            }

            let lead_in_path = link_paths.pop().unwrap();
            let link_path = link_paths.pop().unwrap();

            if prev_point.is_some() {
                // add linking path
                let link_path1: TPath = (
                    link_type as i32,
                    link_path
                        .iter()
                        .map(|pt| (pt.x as f64 / sf, pt.y as f64 / sf))
                        .collect(),
                );
                result.push(link_path1);
            }

            // add lead-in move
            let link_path2: TPath = (
                MotionType::Cutting as i32,
                lead_in_path
                    .iter()
                    .map(|pt| (pt.x as f64 / sf, pt.y as f64 / sf))
                    .collect(),
            );

            result.push(link_path2);
        }

        Some(result)
    }

    /// Returns the new toolPos and toolDir after lead out.
    pub(crate) fn append_tool_path(
        &self,
        output: &mut AdaptiveOutput,
        pass_tool_path: &Path64,
        link_path: &TPaths,
        cleared: &mut ClearedArea,
        tool_bound_paths: &Paths64,
    ) -> Option<(Point64, PointD)> {
        let mut result: Option<(Point64, PointD)> = None; // new toolPos and toolDir after lead out
        let sf = self.scale_factor as f64;

        for lp in link_path {
            output.adaptive_paths.push(lp.clone());
        }

        let mut cut_path: TPath = (MotionType::Cutting as i32, Vec::new());
        for p in pass_tool_path {
            let next_t: DPoint = (p.x as f64 / sf, p.y as f64 / sf);
            cut_path.1.push(next_t);
        }

        if !cut_path.1.is_empty() {
            output.adaptive_paths.push(cut_path);

            // plan the lead out
            if pass_tool_path.len() >= 2 {
                let prev_point = *pass_tool_path.last().unwrap();
                let prev_dir = get_path_direction_v(pass_tool_path, pass_tool_path.len() - 1);

                let mut clp_path_index = 0usize;
                let mut clp_segment_index = 0usize;
                let mut clp_parameter = 0.0;
                let mut clp = p64(0, 0);
                let dist_to_bounds = distance_point_to_paths_sqrd(
                    tool_bound_paths,
                    &prev_point,
                    &mut clp,
                    &mut clp_path_index,
                    &mut clp_segment_index,
                    &mut clp_parameter,
                );

                let mut boundary_dir =
                    get_path_direction_v(&tool_bound_paths[clp_path_index], clp_segment_index);
                let beacon_offset = cmax(
                    cmin(self.step_over_scaled, path_length(pass_tool_path) / 2.0) * 1.5,
                    8.0 * Self::MIN_STEP_CLIPPER,
                );
                if dist_to_bounds > beacon_offset {
                    boundary_dir = prev_dir; // if boundary is far away, use beacon to leave the path
                }
                let mut beacon_dir = pd(prev_dir.x - boundary_dir.y, prev_dir.y + boundary_dir.x);
                normalize_v(&mut beacon_dir);

                let beacon = p64r(
                    prev_point.x as f64 + beacon_offset * beacon_dir.x,
                    prev_point.y as f64 + beacon_offset * beacon_dir.y,
                );

                let mut lead_out_path = Path64::new();
                let ok = self.make_lead_path(
                    false,
                    &prev_point,
                    &prev_dir,
                    beacon,
                    cleared,
                    tool_bound_paths,
                    &mut lead_out_path,
                    output,
                );

                if ok && !lead_out_path.is_empty() {
                    // smooth path
                    let mut lead_out_paths: Paths64 = vec![lead_out_path];
                    smooth_paths(&mut lead_out_paths, 0.1 * self.step_over_scaled, 1, 4);
                    let lead_out_path = lead_out_paths.pop().unwrap();

                    // scale and output
                    let out: TPath = (
                        MotionType::Cutting as i32,
                        lead_out_path
                            .iter()
                            .map(|p| (p.x as f64 / sf, p.y as f64 / sf))
                            .collect(),
                    );
                    output.adaptive_paths.push(out);
                    cleared.expand_cleared(&lead_out_path);

                    let p2 = *lead_out_path.last().unwrap();
                    let p1 = if lead_out_path.len() >= 2 {
                        lead_out_path[lead_out_path.len() - 2]
                    } else {
                        prev_point
                    };
                    let dir = direction_v(&p1, &p2);

                    result = Some((p2, dir));
                }
            }
        }

        result
    }

    /// `force` defaults to false upstream.
    pub(crate) fn check_report_progress(
        &mut self,
        progress_paths: &mut TPaths,
        force: bool,
        progress_callback: &mut dyn FnMut(&TPaths) -> bool,
    ) {
        if !force && (crate::clock::clock() - self.last_progress_time < Self::PROGRESS_TICKS) {
            return; // not yet
        }
        self.last_progress_time = crate::clock::clock();
        if progress_paths.is_empty() {
            return;
        }
        if progress_callback(progress_paths) {
            self.stop_processing = true; // if the callback returns true signal stop processing
        }
        // clean the paths - keep the last point
        if progress_paths.last().unwrap().1.is_empty() {
            return;
        }
        let next = *progress_paths.last().unwrap().1.last().unwrap();
        while progress_paths.len() > 1 {
            progress_paths.pop();
        }
        progress_paths[0].1.clear();
        progress_paths[0].0 = MotionType::Cutting as i32;
        progress_paths[0].1.push(next);
    }

    /// `mt` defaults to MotionType::mtCutting upstream.
    pub(crate) fn add_paths_to_progress(
        &self,
        progress_paths: &mut TPaths,
        paths: &Paths64,
        mt: MotionType,
    ) {
        let sf = self.scale_factor as f64;
        for pth in paths {
            if !pth.is_empty() {
                let mut tp: TPath = (mt as i32, Vec::new());
                for pt in pth {
                    tp.1.push((pt.x as f64 / sf, pt.y as f64 / sf));
                }
                tp.1.push((pth[0].x as f64 / sf, pth[0].y as f64 / sf));
                progress_paths.push(tp);
            }
        }
    }
}
