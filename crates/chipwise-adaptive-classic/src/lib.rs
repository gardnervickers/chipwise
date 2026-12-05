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

// Translated to Rust for Chipwise from FreeCAD src/Mod/CAM/libarea/Adaptive.hpp
// and Adaptive.cpp (see README.md for the upstream commit and the deviations).

//! Classic Adaptive: FreeCAD's 2D adaptive clearing algorithm, translated
//! function by function from `src/Mod/CAM/libarea/Adaptive.cpp`.
//!
//! Module map (upstream section -> module):
//! - `Adaptive.hpp` public types and `Adaptive2d` members -> this file
//! - "Utils - inline" / "Utils" -> [`utils`]
//! - `ClearedArea` -> [`cleared_area`]
//! - `Interpolation` -> [`interpolation`]
//! - `Adaptive2d::CalcCutArea` -> [`cut_area`]
//! - `Adaptive2d::ApplyStockToLeave`, `Adaptive2d::Execute` -> [`execute`]
//! - `FindEntryPoint` .. `AddPathsToProgress` -> [`linking`]
//! - `PathIntersectArea`, `ProcessPolyNode` -> [`process`]
//! - libstdc++ `std::sort` (needed for identical tie order) -> [`cpp_sort`]

// Keep upstream's statement shapes so the code diffs cleanly against the C++.
#![allow(
    clippy::collapsible_if,
    clippy::manual_range_contains,
    clippy::needless_range_loop
)]

mod cleared_area;
mod cpp_sort;
mod cut_area;
mod execute;
mod interpolation;
mod linking;
mod process;
mod utils;

use clipper2_rust::Paths64;

/// numeric tolerance (upstream `NTOL`)
pub const NTOL: f64 = 1.0e-7;

/// Upstream `MotionType`; paths carry it as an `i32` (see [`TPath`]).
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionType {
    /// `mtCutting`
    Cutting = 0,
    /// `mtLinkClear`
    LinkClear = 1,
    /// `mtLinkNotClear`
    LinkNotClear = 2,
    /// `mtLinkClearAtPrevPass` (unused upstream)
    LinkClearAtPrevPass = 3,
}

/// Upstream `OperationType`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationType {
    /// `otClearingInside`
    ClearingInside = 0,
    /// `otClearingOutside`
    ClearingOutside = 1,
    /// `otProfilingInside`
    ProfilingInside = 2,
    /// `otProfilingOutside`
    ProfilingOutside = 3,
}

impl OperationType {
    /// Maps the upstream integer value to the enum.
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            0 => Some(Self::ClearingInside),
            1 => Some(Self::ClearingOutside),
            2 => Some(Self::ProfilingInside),
            3 => Some(Self::ProfilingOutside),
            _ => None,
        }
    }
}

pub type DPoint = (f64, f64);
pub type DPath = Vec<DPoint>;
pub type DPaths = Vec<DPath>;
/// first parameter is MotionType (an int upstream, kept as `i32`)
pub type TPath = (i32, DPath);
pub type TPaths = Vec<TPath>;

/// Upstream `AdaptiveOutput`.
#[derive(Clone, Debug, Default)]
pub struct AdaptiveOutput {
    pub helix_center_point: DPoint,
    pub start_point: DPoint,
    pub adaptive_paths: TPaths,
    /// MotionType value. Upstream leaves it uninitialised when no start point is found;
    /// here it is 0 in that case.
    pub return_motion_type: i32,
    /// Total area cleared in this operation. Upstream leaves it uninitialised when no
    /// start point is found; here it is 0 in that case.
    pub cleared_area: f64,
    /// Clipper integer units per mm used in this operation
    pub clipper_scale: f64,

    // Warning/error flags
    pub start_point_not_found: bool,
    pub lead_path_failed: bool,
    pub unexpected_rotate_iterations: bool,
    pub too_many_failed_engagements: bool,
    pub uncleared_area_remains: bool,
    pub failed_to_set_up_finishing_pass: bool,
    pub finishing_lead_in_failed: bool,
}

impl AdaptiveOutput {
    /// The seven upstream warning flags in declaration order.
    pub fn flags(&self) -> [bool; 7] {
        [
            self.start_point_not_found,
            self.lead_path_failed,
            self.unexpected_rotate_iterations,
            self.too_many_failed_engagements,
            self.uncleared_area_remains,
            self.failed_to_set_up_finishing_pass,
            self.finishing_lead_in_failed,
        ]
    }
}

/// POSIX `CLOCKS_PER_SEC`
pub(crate) const CLOCKS_PER_SEC: i64 = 1_000_000;

/// Upstream `Adaptive2d`. State is isolated per instance, as upstream.
#[derive(Clone, Debug)]
pub struct Adaptive2d {
    pub tool_diameter: f64,
    pub helix_ramp_target_diameter: f64,
    pub helix_ramp_min_diameter: f64,
    pub step_over_factor: f64,
    pub tolerance: f64,
    pub stock_to_leave: f64,
    pub force_inside_out: bool,
    pub finishing_profile: bool,
    /// keep tool down distance ratio
    pub keep_tool_down_dist_ratio: f64,
    pub op_type: OperationType,

    // private (upstream members; `results` and `stockInputPaths` persist between
    // Execute calls exactly as upstream)
    results: Vec<AdaptiveOutput>,
    stock_input_paths: Paths64,
    scale_factor: i64,
    step_over_scaled: f64,
    tool_radius_scaled: i64,
    finish_pass_offset_scaled: i64,
    helix_ramp_max_radius_scaled: i64,
    helix_ramp_min_radius_scaled: i64,
    reference_cut_area: f64,
    optimal_cut_area_pd: f64,
    stop_processing: bool,
    current_region: i32,
    last_progress_time: i64,
}

impl Default for Adaptive2d {
    fn default() -> Self {
        Self::new()
    }
}

impl Adaptive2d {
    // Derivation for MIN_STEP_CLIPPER: see Adaptive.hpp upstream; MSC = 16 * 3 (> 38).
    pub(crate) const MIN_STEP_CLIPPER: f64 = 16.0 * 3.0;
    pub(crate) const MAX_ITERATIONS: i32 = 30;
    /// how precise to match the cut area to optimal, reasonable value: 0.05 = 5%
    pub(crate) const AREA_ERROR_FACTOR: f64 = 0.05;
    /// used for angle prediction
    pub(crate) const ANGLE_HISTORY_POINTS: usize = 3;
    /// gyro points - used for angle smoothing
    pub(crate) const DIRECTION_SMOOTHING_BUFLEN: i32 = 3;

    /// should be >sqrt(2)
    pub(crate) const CLEAN_PATH_TOLERANCE: f64 = 1.415;
    /// should be >sqrt(2)
    pub(crate) const FINISHING_CLEAN_PATH_TOLERANCE: f64 = 1.415;
    /// finish at this fraction of stepover
    pub(crate) const FINISHING_THICKNESS_SCALE: f64 = 1.0 / 10.0;

    /// limit used while debugging (`__LONG_MAX__`)
    pub(crate) const PASSES_LIMIT: i64 = i64::MAX;
    /// limit used while debugging (`__LONG_MAX__`)
    pub(crate) const POINTS_PER_PASS_LIMIT: i64 = i64::MAX;
    /// progress report interval
    pub(crate) const PROGRESS_TICKS: i64 = CLOCKS_PER_SEC / 10;

    pub fn new() -> Self {
        Self {
            tool_diameter: 5.0,
            helix_ramp_target_diameter: 0.0,
            helix_ramp_min_diameter: 0.0,
            step_over_factor: 0.2,
            tolerance: 0.1,
            stock_to_leave: 0.0,
            force_inside_out: true,
            finishing_profile: true,
            keep_tool_down_dist_ratio: 3.0,
            op_type: OperationType::ClearingInside,
            results: Vec::new(),
            stock_input_paths: Paths64::new(),
            scale_factor: 100,
            step_over_scaled: 1.0,
            tool_radius_scaled: 10,
            finish_pass_offset_scaled: 0,
            helix_ramp_max_radius_scaled: 0,
            helix_ramp_min_radius_scaled: 0,
            reference_cut_area: 0.0,
            optimal_cut_area_pd: 0.0,
            stop_processing: false,
            current_region: 0,
            last_progress_time: 0,
        }
    }
}

pub(crate) mod clock {
    //! CPU time in `clock()` units (microseconds), used for upstream's link-path
    //! resolution budget and progress interval. Upstream calls C `clock()`, which is
    //! process CPU time; here it is the calling thread's CPU time, so the budget does
    //! not depend on what other threads of the host process are doing. Where the
    //! thread clock is unavailable this falls back to `clock()`.
    use core::ffi::c_long;

    unsafe extern "C" {
        #[link_name = "clock"]
        fn c_clock() -> c_long;
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    mod thread {
        use core::ffi::c_int;

        #[repr(C)]
        pub(super) struct Timespec {
            pub(super) tv_sec: i64,
            pub(super) tv_nsec: i64,
        }

        #[cfg(target_os = "linux")]
        pub(super) const CLOCK_THREAD_CPUTIME_ID: c_int = 3;
        #[cfg(target_os = "macos")]
        pub(super) const CLOCK_THREAD_CPUTIME_ID: c_int = 16;

        unsafe extern "C" {
            pub(super) fn clock_gettime(clock_id: c_int, tp: *mut Timespec) -> c_int;
        }
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    fn thread_cpu_micros() -> Option<i64> {
        let mut ts = thread::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid, writable timespec for the duration of the call.
        let rc = unsafe { thread::clock_gettime(thread::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        (rc == 0).then(|| ts.tv_sec * 1_000_000 + ts.tv_nsec / 1_000)
    }

    #[cfg(not(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    )))]
    fn thread_cpu_micros() -> Option<i64> {
        None
    }

    pub(crate) fn clock() -> i64 {
        // SAFETY: clock() takes no arguments and has no preconditions.
        thread_cpu_micros().unwrap_or_else(|| unsafe { c_clock() as i64 })
    }
}
