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
// ("Cleared area bounding support": class ClearedArea).

use clipper2_rust::{EndType, FillRule, Path64, Paths64, Point64};

use crate::utils::{
    BoundBox, CLEAN_POLYGONS_TOLERANCE, intersect, offset_path, p64,
    simplify_paths_filter_pancakes, union2,
};

#[derive(Clone, Debug)]
pub(crate) struct ClearedArea {
    cleared_paths: Paths64,
    cleared_bounded_window: Paths64,
    cleared_bounded_clipped: Paths64,

    tool_radius_scaled: i64,
    cleared_bb_window: BoundBox,
    cleared_bb_clipped_in_focus: BoundBox,

    bbox_clipped_invalid: bool,
    bbox_paths_invalid: bool,
    cleared_bounded_window_scale: i32,
}

impl ClearedArea {
    pub(crate) fn new(p_tool_radius_scaled: i64) -> Self {
        Self {
            cleared_paths: Paths64::new(),
            cleared_bounded_window: Paths64::new(),
            cleared_bounded_clipped: Paths64::new(),
            tool_radius_scaled: p_tool_radius_scaled,
            cleared_bb_window: BoundBox::default(),
            cleared_bb_clipped_in_focus: BoundBox::default(),
            bbox_clipped_invalid: false,
            bbox_paths_invalid: false,
            cleared_bounded_window_scale: 10,
        }
    }

    pub(crate) fn set_cleared_paths(&mut self, paths: &Paths64) {
        self.cleared_paths = paths.clone();
        self.bbox_paths_invalid = true;
        self.bbox_clipped_invalid = true;
    }

    pub(crate) fn add_cleared_paths(&mut self, paths: &Paths64) {
        self.cleared_paths = union2(&self.cleared_paths, paths, FillRule::EvenOdd);
        self.cleared_paths =
            simplify_paths_filter_pancakes(&self.cleared_paths, CLEAN_POLYGONS_TOLERANCE);
        self.bbox_paths_invalid = true;
        self.bbox_clipped_invalid = true;
    }

    pub(crate) fn expand_cleared(&mut self, to_clear_tool_path: &Path64) {
        if to_clear_tool_path.is_empty() {
            return;
        }
        let tool_cover_poly = offset_path(
            to_clear_tool_path,
            (self.tool_radius_scaled + 1) as f64,
            EndType::Round,
            clipper2_rust::JoinType::Round,
        );
        self.cleared_paths = union2(&self.cleared_paths, &tool_cover_poly, FillRule::EvenOdd);
        self.cleared_paths =
            simplify_paths_filter_pancakes(&self.cleared_paths, CLEAN_POLYGONS_TOLERANCE);
        self.bbox_paths_invalid = true;
        self.bbox_clipped_invalid = true;
    }

    /// get cleared area/poly bounded to toolbox
    pub(crate) fn get_bounded_cleared_area_clipped(
        &mut self,
        tool_pos: &Point64,
        delta: i32,
    ) -> &Paths64 {
        // first, attempt to serve this query from cache
        let tool_bb = BoundBox::from_circle(tool_pos, delta as i64);
        if !self.bbox_clipped_invalid && self.cleared_bb_clipped_in_focus.contains(&tool_bb) {
            return &self.cleared_bounded_clipped;
        }

        // second, check if the window needs to be recomputed
        if self.bbox_clipped_invalid || !self.cleared_bb_window.contains(&tool_bb) {
            let delta_window = (delta * self.cleared_bounded_window_scale) as i64;
            self.cleared_bb_window
                .set_first_point(&p64(tool_pos.x - delta_window, tool_pos.y - delta_window));
            self.cleared_bb_window
                .add_point(&p64(tool_pos.x + delta_window, tool_pos.y + delta_window));

            let bb_path: Path64 = vec![
                p64(tool_pos.x - delta_window, tool_pos.y - delta_window),
                p64(tool_pos.x + delta_window, tool_pos.y - delta_window),
                p64(tool_pos.x + delta_window, tool_pos.y + delta_window),
                p64(tool_pos.x - delta_window, tool_pos.y + delta_window),
            ];
            self.cleared_bounded_window =
                intersect(&vec![bb_path], &self.cleared_paths, FillRule::EvenOdd);
        }

        // finally, perform the query using data from the window
        let delta = delta as i64;
        self.cleared_bb_clipped_in_focus
            .set_first_point(&p64(tool_pos.x - delta, tool_pos.y - delta));
        self.cleared_bb_clipped_in_focus
            .add_point(&p64(tool_pos.x + delta, tool_pos.y + delta));

        let bb_path: Path64 = vec![
            p64(tool_pos.x - delta, tool_pos.y - delta),
            p64(tool_pos.x + delta, tool_pos.y - delta),
            p64(tool_pos.x + delta, tool_pos.y + delta),
            p64(tool_pos.x - delta, tool_pos.y + delta),
        ];
        self.cleared_bounded_clipped = intersect(
            &vec![bb_path],
            &self.cleared_bounded_window,
            FillRule::EvenOdd,
        );

        self.bbox_clipped_invalid = false;
        &self.cleared_bounded_clipped
    }

    /// get full cleared area
    pub(crate) fn get_cleared(&self) -> &Paths64 {
        &self.cleared_paths
    }
}
