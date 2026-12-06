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
// ("Linear Interpolation - area vs angle": struct InterpItem, class Interpolation).

use clipper2_rust::Point64;
use std::f64::consts::PI;

use crate::utils::{cmax, cmin};

#[derive(Clone, Copy, Debug)]
pub(crate) struct InterpItem {
    pub angle: (f64, Point64),
    pub error: f64,
    pub is_conventional: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Interpolation {
    // {{angle, clipper point}, error}
    pub m_min: Option<InterpItem>,
    pub m_max: Option<InterpItem>,
}

impl Interpolation {
    pub(crate) const MIN_ANGLE: f64 = -PI / 4.0;
    pub(crate) const MAX_ANGLE: f64 = PI / 4.0;

    pub(crate) fn clear(&mut self) {
        self.m_min = None;
        self.m_max = None;
    }

    pub(crate) fn both_sides(&self) -> bool {
        match (&self.m_min, &self.m_max) {
            (Some(mn), Some(mx)) => {
                mn.error < 0.0 && mx.error >= 0.0 && (!mn.is_conventional || !mx.is_conventional)
            }
            _ => false,
        }
    }

    /// adds point keeping the incremental order of areas for interpolation to work correctly
    pub(crate) fn add_point(
        &mut self,
        error: f64,
        angle: (f64, Point64),
        allow_skip: bool,
        is_conventional: bool,
    ) {
        let new_item = InterpItem {
            angle,
            error,
            is_conventional,
        };

        if self.m_min.is_none() {
            self.m_min = Some(new_item);
        } else if self.m_max.is_none() {
            self.m_max = Some(new_item);
            if self.m_min.unwrap().error > self.m_max.unwrap().error {
                std::mem::swap(&mut self.m_min, &mut self.m_max);
            }
        } else if is_conventional
            && (self.m_min.unwrap().is_conventional ^ self.m_max.unwrap().is_conventional)
        {
            if !allow_skip {
                if self.m_min.unwrap().is_conventional {
                    self.m_min = None;
                } else {
                    self.m_max = None;
                }
                self.add_point(error, angle, false, is_conventional);
            }
        } else if self.both_sides() {
            if error < 0.0 {
                self.m_min = Some(new_item);
            } else {
                self.m_max = Some(new_item);
            }
        } else {
            let mn = self.m_min.unwrap();
            let mx = self.m_max.unwrap();
            if allow_skip
                && error.abs() > mn.error.abs()
                && error.abs() > mx.error.abs()
                && (is_conventional || !mn.is_conventional || !mx.is_conventional)
            {
                return;
            }

            if mn.is_conventional ^ mx.is_conventional {
                if mn.is_conventional {
                    self.m_min = None;
                } else {
                    self.m_max = None;
                }
            } else if mn.error.abs() > mx.error.abs() {
                self.m_min = None;
            } else {
                self.m_max = None;
            }
            self.add_point(error, angle, false, is_conventional);
        }
    }

    pub(crate) fn interpolate_angle(&self) -> f64 {
        let Some(mn) = self.m_min else {
            return Self::MIN_ANGLE;
        };
        let Some(mx) = self.m_max else {
            return Self::MAX_ANGLE;
        };
        let mut p = (0.0 - mn.error) / (mx.error - mn.error);

        // Ensure search is sufficiently efficient -- this is a compromise
        // between binary search (p = 0.5, guaranteed search completion in log
        // time) and following linear interpolation completely (often faster
        // since area cut is locally linear in movement angle)
        const MIN_INTERP: f64 = 0.2;
        p = cmax(cmin(p, 1.0 - MIN_INTERP), MIN_INTERP);

        mn.angle.0 * (1.0 - p) + mx.angle.0 * p
    }

    pub(crate) fn clamp_angle(&self, angle: f64) -> f64 {
        cmax(cmin(angle, Self::MAX_ANGLE), Self::MIN_ANGLE)
    }

    #[allow(dead_code)] // unused upstream as well
    pub(crate) fn get_point_count(&self) -> usize {
        usize::from(self.m_min.is_some()) + usize::from(self.m_max.is_some())
    }
}
