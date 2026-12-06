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
// (Adaptive2d::ApplyStockToLeave and Adaptive2d::Execute).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use clipper2_rust::{
    ClipType, Clipper64, ClipperOffset, EndType, FillRule, JoinType, Path64, Paths64, Point64,
    PointInPolygonResult, area, is_positive, translate_path,
};

use crate::cpp_sort::cpp_sort;
use crate::utils::{
    cmax, cmin, connect_paths, deduplicate_paths, difference, filter_close_values,
    get_path_nesting_level, offset_path, offset_paths, offset_paths_d, p64, pip, simplify_path64,
    union1, union2,
};
use crate::{Adaptive2d, AdaptiveOutput, DPaths, NTOL, OperationType, TPaths};

impl Adaptive2d {
    pub(crate) fn apply_stock_to_leave(&self, input_paths: &mut Paths64) {
        if self.stock_to_leave > NTOL {
            if self.op_type == OperationType::ClearingOutside
                || self.op_type == OperationType::ProfilingOutside
            {
                *input_paths =
                    offset_paths_d(input_paths, self.stock_to_leave * self.scale_factor as f64);
            } else {
                *input_paths =
                    offset_paths_d(input_paths, -self.stock_to_leave * self.scale_factor as f64);
            }
        } else {
            // no offset needed, but do some minimal smoothing
            *input_paths = offset_paths_d(input_paths, -1.0);
            filter_close_values(input_paths);
            *input_paths = offset_paths_d(input_paths, 1.0);
            filter_close_values(input_paths);
        }
    }

    /// Upstream `Adaptive2d::Execute`. The callback receives progress paths; returning
    /// true stops processing. Returns all results accumulated by this instance (upstream
    /// keeps `results` as a member, so repeated calls accumulate).
    pub fn execute(
        &mut self,
        stock_paths: &DPaths,
        paths: &DPaths,
        cleared_paths: &DPaths,
        progress_callback_fn: &mut dyn FnMut(&TPaths) -> bool,
    ) -> Vec<AdaptiveOutput> {
        //**********************************
        // Initializations
        //**********************************

        // keep the tolerance in workable range
        self.tolerance = cmax(self.tolerance, 0.01);
        self.tolerance = cmin(self.tolerance, 1.0);

        // 1/"tolerance" = number of min-size adaptive steps per stepover
        self.scale_factor = (Self::MIN_STEP_CLIPPER
            / self.tolerance
            / cmin(1.0, self.step_over_factor * self.tool_diameter))
            as i64;

        self.current_region = 0;
        // (upstream prints the tool diameter and min step size to stdout here)

        self.tool_radius_scaled = (self.tool_diameter * self.scale_factor as f64 / 2.0) as i64;
        self.step_over_scaled = self.tool_radius_scaled as f64 * self.step_over_factor;
        self.last_progress_time = crate::clock::clock();
        self.stop_processing = false;

        if self.helix_ramp_target_diameter < NTOL {
            self.helix_ramp_target_diameter = self.tool_diameter;
        }
        self.helix_ramp_target_diameter = cmin(self.helix_ramp_target_diameter, self.tool_diameter);
        self.helix_ramp_min_diameter = cmax(self.helix_ramp_min_diameter, self.tool_diameter / 8.0);
        self.helix_ramp_target_diameter = cmax(
            self.helix_ramp_target_diameter,
            self.helix_ramp_min_diameter,
        );

        self.helix_ramp_max_radius_scaled =
            (self.helix_ramp_target_diameter * self.scale_factor as f64 / 2.0) as i64;
        self.helix_ramp_min_radius_scaled =
            (self.helix_ramp_min_diameter * self.scale_factor as f64 / 2.0) as i64;
        self.finish_pass_offset_scaled = if self.finishing_profile {
            (self.step_over_scaled * Self::FINISHING_THICKNESS_SCALE) as i64
        } else {
            0
        };

        let sf = self.scale_factor as f64;
        let trs = self.tool_radius_scaled;

        // generate tool shape
        let tool_geometry_paths = offset_path(
            &vec![p64(0, 0)],
            trs as f64,
            EndType::Round,
            JoinType::Round,
        );
        let tool_geometry = &tool_geometry_paths[0];
        // calculate reference area
        let slot_cut = translate_path(tool_geometry, trs / 2, 0);
        let crossing = difference(
            &vec![tool_geometry.clone()],
            &vec![slot_cut],
            FillRule::EvenOdd,
        );
        self.reference_cut_area = area(&crossing[0]).abs();
        self.optimal_cut_area_pd =
            2.0 * self.step_over_factor * self.reference_cut_area / trs as f64;

        //******************************
        // Convert input paths to clipper
        //******************************
        let mut converted = Paths64::new();
        for pth in paths {
            let mut path = Path64::new();
            for pt in pth {
                path.push(p64((pt.0 * sf) as i64, (pt.1 * sf) as i64));
            }
            converted.push(simplify_path64(
                &path,
                Self::FINISHING_CLEAN_PATH_TOLERANCE,
                false,
            ));
        }
        let mut input_paths = Paths64::new();
        deduplicate_paths(&converted, &mut input_paths);
        let tmp = input_paths.clone();
        connect_paths(tmp, &mut input_paths);
        input_paths = union1(&input_paths, FillRule::EvenOdd);
        self.apply_stock_to_leave(&mut input_paths);

        //*************************
        // convert stock paths
        //*************************
        for pth in stock_paths {
            let mut path = Path64::new();
            for pt in pth {
                path.push(p64((pt.0 * sf) as i64, (pt.1 * sf) as i64));
            }
            self.stock_input_paths.push(path);
        }

        // Convert cleared area
        let mut initial_cleared_paths = Paths64::new();
        for pth in cleared_paths {
            let mut p = Path64::new();
            for pt in pth {
                let x = (pt.0 * sf) as i64;
                let y = (pt.1 * sf) as i64;
                p.push(p64(x, y));
            }
            initial_cleared_paths.push(p);
        }
        initial_cleared_paths = union1(&initial_cleared_paths, FillRule::EvenOdd);

        self.stock_input_paths = union1(&self.stock_input_paths, FillRule::EvenOdd);

        // 1) If outer clearing: add stock path to inputs
        if self.op_type == OperationType::ClearingOutside {
            for p in &self.stock_input_paths {
                input_paths.push(p.clone());
            }
        }

        // 2) Fix input path orientation
        for i in 0..input_paths.len() {
            // nesting count includes self, so odd is positive orientation
            let nesting = get_path_nesting_level(&input_paths[i], &input_paths);
            if (nesting % 2 == 1) ^ is_positive(&input_paths[i]) {
                input_paths[i].reverse();
            }
        }

        // 3) Set Z=1 on all input paths to tag them as needing a finishing pass
        for input_path in input_paths.iter_mut() {
            for p in input_path.iter_mut() {
                p.z = 1;
            }
        }

        // 4) Turn profiles into areas; mark new paths as unfinished (Z=0) and then union
        if self.op_type == OperationType::ProfilingOutside
            || self.op_type == OperationType::ProfilingInside
        {
            // offset by an extra finishPassOffsetScaled to compensate for undoing that later
            let mut offset = ((2
                * (trs + self.helix_ramp_max_radius_scaled + self.finish_pass_offset_scaled))
                as f64
                + Self::MIN_STEP_CLIPPER) as i64;
            if self.op_type == OperationType::ProfilingInside {
                offset = -offset;
            }

            let mut full_paths = Paths64::new();

            for input_path in input_paths.iter_mut() {
                let mut offset_paths_v =
                    offset_path(input_path, offset as f64, EndType::Polygon, JoinType::Round);

                if is_positive(input_path) ^ (offset > 0) {
                    input_path.reverse();
                }
                let mut clips: Paths64 = vec![input_path.clone()];
                for offset_path_v in offset_paths_v.iter_mut() {
                    for p in offset_path_v.iter_mut() {
                        p.z = 0;
                    }
                    if is_positive(offset_path_v) ^ (offset < 0) {
                        offset_path_v.reverse();
                    }
                    clips.push(offset_path_v.clone());
                }
                full_paths = union2(&full_paths, &clips, FillRule::EvenOdd);
            }

            input_paths = full_paths;
        }

        // 5) If going outside the stock is allowed, add regionOutsideStock to both inputPaths
        // and clearedArea. Use Z=0 to mark the stock boundary as not needing to be finished
        if !self.force_inside_out {
            // 5a) Shrink the stock boundary to ensure overlap with input paths that hit the
            // boundary
            let mut stock_rev = offset_paths_d(&self.stock_input_paths, -2.0);
            for p in stock_rev.iter_mut() {
                p.reverse();
            }

            // 5b) Create outside-of-stock region
            let overshoot_distance = (4 * trs) as f64 + self.stock_to_leave * sf;
            let mut outside_of_stock = offset_paths(
                &self.stock_input_paths,
                overshoot_distance,
                EndType::Polygon,
                JoinType::Square,
            );

            // 5c) Union input paths with stock regions
            let mut clip = Clipper64::new();
            clip.add_subject(&input_paths);
            clip.add_clip(&stock_rev);
            clip.add_clip(&outside_of_stock);

            // Z callback: output Z=1 if both vertices of either input edge have Z=1.
            clip.set_z_callback(
                |e1bot: &Point64,
                 e1top: &Point64,
                 e2bot: &Point64,
                 e2top: &Point64,
                 pt: &mut Point64| {
                    let edge1_has_z1 = e1bot.z == 1 && e1top.z == 1;
                    let edge2_has_z1 = e2bot.z == 1 && e2top.z == 1;
                    pt.z = if edge1_has_z1 || edge2_has_z1 { 1 } else { 0 };
                },
            );

            clip.execute(ClipType::Union, FillRule::EvenOdd, &mut input_paths, None);

            // 5d) Update cleared area
            outside_of_stock = offset_paths(
                &self.stock_input_paths,
                (100 * trs) as f64,
                EndType::Polygon,
                JoinType::Square,
            );

            clip.clear();
            clip.add_subject(&initial_cleared_paths);
            clip.add_clip(&stock_rev);
            clip.add_clip(&outside_of_stock);
            clip.execute(
                ClipType::Union,
                FillRule::EvenOdd,
                &mut initial_cleared_paths,
                None,
            );
        }

        // 5e) Use initialClearedPaths to zero out Z-values for parts of the input paths that
        // do not need to be finished (see the long upstream comment: the input boundary is
        // intersected, as an open path, with the non-cleared area and re-assembled with
        // z=0/z=1 tags).
        {
            // Compute noncleared area = stock - cleared
            let mut clip_diff = Clipper64::new();
            clip_diff.add_subject(&self.stock_input_paths);
            clip_diff.add_clip(&initial_cleared_paths);
            let mut noncleared_paths = Paths64::new();
            clip_diff.execute(
                ClipType::Difference,
                FillRule::EvenOdd,
                &mut noncleared_paths,
                None,
            );

            let mut updated_paths = Paths64::new();
            for path in &input_paths {
                // Create a copy of the path with z value specifying the index (z = index + 1)
                let mut indexed_path = Path64::new();
                for (i, q) in path.iter().enumerate() {
                    indexed_path.push(Point64::new_z(q.x, q.y, (i + 1) as i64));
                }
                // Explicitly close the path (the end vertex shares the start vertex's z)
                indexed_path.push(indexed_path[0]);

                // Prepare structures to store information about newly generated points
                let first_new_z: i32 = path.len() as i32 + 2;
                struct ZState {
                    next_new_z: i32,
                    new_z_position: BTreeMap<i32, f64>,
                    new_z_needs_finishing: BTreeMap<i32, i64>,
                }
                let state = Rc::new(RefCell::new(ZState {
                    next_new_z: first_new_z,
                    new_z_position: BTreeMap::new(),
                    new_z_needs_finishing: BTreeMap::new(),
                }));
                let path_rc = Rc::new(path.clone());

                // Create a new clipper object to avoid overwriting the z callback of the main one
                let mut clip2 = Clipper64::new();
                {
                    let state = Rc::clone(&state);
                    let path = Rc::clone(&path_rc);
                    clip2.set_z_callback(
                        move |e1bot: &Point64,
                              e1top: &Point64,
                              _e2bot: &Point64,
                              _e2top: &Point64,
                              pt: &mut Point64| {
                            let mut st = state.borrow_mut();
                            // If the split-edge point is actually at an edge then we have no
                            // need for a new z-value. Otherwise, generate a new z value
                            if pt.x == e1bot.x && pt.y == e1bot.y {
                                pt.z = e1bot.z;
                                return;
                            }
                            if pt.x == e1top.x && pt.y == e1top.y {
                                pt.z = e1top.z;
                                return;
                            }
                            pt.z = st.next_new_z as i64;
                            st.next_new_z += 1;

                            // Compute distance from e1bot to e1top
                            let dx_total = (e1top.x - e1bot.x) as f64;
                            let dy_total = (e1top.y - e1bot.y) as f64;
                            let dist_total = (dx_total * dx_total + dy_total * dy_total).sqrt();

                            // Compute distance from e1bot to pt
                            let dx_pt = (pt.x - e1bot.x) as f64;
                            let dy_pt = (pt.y - e1bot.y) as f64;
                            let dist_pt = (dx_pt * dx_pt + dy_pt * dy_pt).sqrt();

                            // The final edge connects z=path.size() to z=1; interpolate
                            // between path.size() and path.size() + 1 instead.
                            let n = path.len();
                            let e1bot_effective = if e1bot.z as usize == 1 && e1top.z as usize == n
                            {
                                (n + 1) as f64
                            } else {
                                e1bot.z as f64
                            };
                            let e1top_effective = if e1top.z == 1 && e1bot.z as usize == n {
                                (n + 1) as f64
                            } else {
                                e1top.z as f64
                            };
                            let interp = dist_pt / dist_total;
                            let interp_z =
                                e1bot_effective + interp * (e1top_effective - e1bot_effective);

                            // Update data structures for the new point
                            st.new_z_position.insert(pt.z as i32, interp_z);

                            let e1bot_finishing = if e1bot.z >= 1 && e1bot.z as usize <= n {
                                path[(e1bot.z - 1) as usize].z
                            } else {
                                *st.new_z_needs_finishing.entry(e1bot.z as i32).or_insert(0)
                            };
                            let e1top_finishing = if e1top.z >= 1 && e1top.z as usize <= n {
                                path[(e1top.z - 1) as usize].z
                            } else {
                                *st.new_z_needs_finishing.entry(e1top.z as i32).or_insert(0)
                            };
                            st.new_z_needs_finishing.insert(
                                pt.z as i32,
                                i64::from(e1bot_finishing != 0 && e1top_finishing != 0),
                            );
                        },
                    );
                }

                // Intersect the input boundary (i.e. open path intersection) with the
                // noncleared area
                clip2.add_open_subject(&vec![indexed_path.clone()]);
                clip2.add_clip(&noncleared_paths);
                let mut unused_closed_paths = Paths64::new();
                let mut noncleared_inputs = Paths64::new();
                clip2.execute(
                    ClipType::Intersection,
                    FillRule::EvenOdd,
                    &mut unused_closed_paths,
                    Some(&mut noncleared_inputs),
                );
                drop(clip2);

                // Collect all points from the intersection result, filtering duplicates
                let mut noncleared_points: Vec<Point64> = Vec::new();
                let mut seen_z: BTreeSet<i64> = BTreeSet::new();
                for noncleared_path in &noncleared_inputs {
                    for pt in noncleared_path {
                        if seen_z.insert(pt.z) {
                            noncleared_points.push(*pt);
                        }
                    }
                }
                indexed_path.pop(); // remove duplicate start point from the input

                let st = state.borrow();
                let new_z_position = &st.new_z_position;
                let pos_of = |p: &Point64| -> f64 {
                    if p.z >= first_new_z as i64 {
                        *new_z_position.get(&(p.z as i32)).expect("newZPosition.at")
                    } else {
                        p.z as f64
                    }
                };

                // Sort the collected points by their position
                cpp_sort(&mut noncleared_points, |p1, p2| pos_of(p1) < pos_of(p2));

                // Reassemble the updated input path with new z-values.
                // Case 1: in the original input only -> cleared, z=0.
                // Case 2: in the intersection only -> new split point, z from parent edge.
                // Case 3: in both -> keep the original z.
                let mut updated_path = Path64::new();
                let mut nc = 0usize;
                let mut ix = 0usize;
                while ix < indexed_path.len() || nc < noncleared_points.len() {
                    let next_noncleared_pos = if nc < noncleared_points.len() {
                        pos_of(&noncleared_points[nc])
                    } else {
                        f64::MAX
                    };
                    let next_path_pos = if ix < indexed_path.len() {
                        indexed_path[ix].z as f64
                    } else {
                        f64::MAX
                    };

                    if next_path_pos < next_noncleared_pos {
                        // Case 1: original point is not in the noncleared region
                        let mut new_pt = path[(indexed_path[ix].z - 1) as usize];
                        new_pt.z = 0;
                        updated_path.push(new_pt);
                        ix += 1;
                    } else if next_noncleared_pos < next_path_pos {
                        // Case 2: newly generated/split-edge point in the noncleared region
                        let mut new_pt = noncleared_points[nc];
                        new_pt.z = *st
                            .new_z_needs_finishing
                            .get(&(new_pt.z as i32))
                            .expect("newZNeedsFinishing.at");
                        updated_path.push(new_pt);
                        nc += 1;
                    } else {
                        // Case 3: the same point is present in both lists
                        let new_pt = path[(indexed_path[ix].z - 1) as usize];
                        updated_path.push(new_pt);
                        ix += 1;
                        nc += 1;
                    }
                }

                updated_paths.push(updated_path);
            }

            input_paths = updated_paths;
        }

        // 6) Compute toolBounds = offset(input paths, -(toolRadius + finishingThickness)).
        // Offset using a Z callback to preserve Z=1 marking; PreserveCollinear avoids
        // optimizing out collinear points with differing z-values
        let mut clipof = ClipperOffset::new(2.0, 0.25, false, false);
        clipof.set_preserve_collinear(true);
        clipof.add_paths(&input_paths, JoinType::Round, EndType::Polygon);

        // Z callback: output Z=1 if both vertices of either input edge have Z=1
        clipof.set_z_callback(
            |e1bot: &Point64,
             e1top: &Point64,
             e2bot: &Point64,
             e2top: &Point64,
             pt: &mut Point64| {
                let edge1_has_z1 = e1bot.z == 1 && e1top.z == 1;
                let edge2_has_z1 = e2bot.z == 1 && e2top.z == 1;
                pt.z = if edge1_has_z1 || edge2_has_z1 { 1 } else { 0 };
            },
        );

        let mut tool_bounds = Paths64::new();
        clipof.execute(
            -((trs + self.finish_pass_offset_scaled) as f64),
            &mut tool_bounds,
        );

        // 7) Loop over connected components of toolBounds: exterior boundaries plus their
        // direct holes are processed together.
        for current in &tool_bounds {
            // nesting % 2 == 1 specifies exterior boundaries
            let nesting = get_path_nesting_level(current, &tool_bounds);
            if nesting % 2 != 0 {
                // current is an exterior boundary; now find all the holes directly inside it
                let mut current_tbp: Paths64 = vec![current.clone()];

                for other in &tool_bounds {
                    if pip(other[0], current) != PointInPolygonResult::IsOutside
                        && get_path_nesting_level(other, &tool_bounds) == nesting + 1
                    {
                        current_tbp.push(other.clone());
                    }
                }

                // 8) finishingPass = offset(currentTBP, finishingThickness)
                clipof.clear();
                clipof.add_paths(&current_tbp, JoinType::Round, EndType::Polygon);

                let mut finishing_pass = Paths64::new();
                clipof.execute(self.finish_pass_offset_scaled as f64, &mut finishing_pass);

                // 9) Compute bounds = offset(currentTBP, toolRadius), shrunk by 3 sqrt(2)
                // units of offset error allowance
                let bound_path = offset_paths_d(
                    &current_tbp,
                    trs as f64 - (3.0 * std::f64::consts::SQRT_2).ceil(),
                );

                // Skip path generation if bounds are fully cleared
                {
                    let bounds_to_clear =
                        difference(&bound_path, &initial_cleared_paths, FillRule::EvenOdd);
                    if bounds_to_clear.is_empty() {
                        continue;
                    }
                }

                // 10) Run core algorithm on (bounds, toolBounds, finishingPass, clearedArea)
                self.process_poly_node(
                    bound_path,
                    current_tbp,
                    finishing_pass,
                    &initial_cleared_paths,
                    progress_callback_fn,
                );
            }
        }

        self.results.clone()
    }
}
