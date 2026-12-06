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

// Translated to Rust for Chipwise: tests of the FreeCAD src/Mod/CAM/libarea/Adaptive.cpp
// translation on small synthetic cases (not part of upstream).

use chipwise_adaptive_classic::{
    Adaptive2d, AdaptiveOutput, DPath, DPaths, MotionType, OperationType, TPaths,
};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> DPath {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

fn run(op: OperationType, d: f64, stock: DPaths, paths: DPaths) -> Vec<AdaptiveOutput> {
    let mut a = Adaptive2d::new();
    a.tool_diameter = d;
    a.step_over_factor = 0.25;
    a.tolerance = 0.1;
    a.op_type = op;
    let mut cb = |_: &TPaths| false;
    a.execute(&stock, &paths, &Vec::new(), &mut cb)
}

/// Signed-distance-free point tests for axis-aligned rectangles.
fn inside(p: (f64, f64), r: (f64, f64, f64, f64), grow: f64) -> bool {
    p.0 >= r.0 - grow && p.0 <= r.2 + grow && p.1 >= r.1 - grow && p.1 <= r.3 + grow
}

fn cut_points(res: &[AdaptiveOutput]) -> Vec<(f64, f64)> {
    res.iter()
        .flat_map(|o| o.adaptive_paths.iter())
        .filter(|p| p.0 == MotionType::Cutting as i32)
        .flat_map(|p| p.1.iter().copied())
        .collect()
}

fn assert_common(res: &[AdaptiveOutput]) {
    assert!(!res.is_empty(), "no regions");
    for o in res {
        assert!(!o.start_point_not_found, "start point not found");
        assert!(
            o.adaptive_paths
                .iter()
                .any(|p| p.0 == MotionType::Cutting as i32 && p.1.len() >= 2),
            "no cutting paths"
        );
        assert_eq!(o.clipper_scale, 480.0);
    }
}

fn cleared(res: &[AdaptiveOutput]) -> f64 {
    res.iter().map(|o| o.cleared_area).sum()
}

/// Area a disc of radius r cannot reach in one convex 90-degree corner.
fn corner_loss(r: f64) -> f64 {
    r * r * (1.0 - std::f64::consts::PI / 4.0)
}

const EPS: f64 = 0.01; // integer rounding and offset error allowance in mm

#[test]
fn rectangle_pocket() {
    let (d, r) = (6.0, 3.0);
    let pocket = (0.0, 0.0, 40.0, 30.0);
    let res = run(
        OperationType::ClearingInside,
        d,
        vec![rect(0.0, 0.0, 40.0, 30.0)],
        vec![rect(0.0, 0.0, 40.0, 30.0)],
    );
    assert_common(&res);
    let expected = 40.0 * 30.0 - 4.0 * corner_loss(r);
    let got = cleared(&res);
    assert!(
        (got - expected).abs() / expected < 0.01,
        "cleared {got} vs {expected}"
    );
    let bounds = (pocket.0 + r, pocket.1 + r, pocket.2 - r, pocket.3 - r);
    for p in cut_points(&res) {
        assert!(
            inside(p, bounds, EPS),
            "cut point {p:?} outside tool-centre bounds"
        );
    }
}

#[test]
fn pocket_with_island() {
    let (d, r) = (6.0, 3.0);
    let outer = (0.0, 0.0, 50.0, 40.0);
    let island = (20.0, 15.0, 30.0, 25.0);
    let res = run(
        OperationType::ClearingInside,
        d,
        vec![rect(0.0, 0.0, 50.0, 40.0)],
        vec![rect(0.0, 0.0, 50.0, 40.0), rect(20.0, 15.0, 30.0, 25.0)],
    );
    assert_common(&res);
    let expected = 50.0 * 40.0 - 10.0 * 10.0 - 4.0 * corner_loss(r);
    let got = cleared(&res);
    assert!(
        (got - expected).abs() / expected < 0.01,
        "cleared {got} vs {expected}"
    );
    let bounds = (outer.0 + r, outer.1 + r, outer.2 - r, outer.3 - r);
    for p in cut_points(&res) {
        assert!(
            inside(p, bounds, EPS),
            "cut point {p:?} outside the pocket bounds"
        );
        // the tool centre keeps a radius off the island (corners: the rounded offset)
        let dx = (island.0 - p.0).max(p.0 - island.2).max(0.0);
        let dy = (island.1 - p.1).max(p.1 - island.3).max(0.0);
        assert!(dx.hypot(dy) >= r - EPS, "cut point {p:?} gouges the island");
    }
}

#[test]
fn outside_clearing_of_block_in_stock() {
    let (d, r) = (6.0, 3.0);
    let stock = (0.0, 0.0, 60.0, 50.0);
    let block = (20.0, 15.0, 40.0, 35.0);
    let res = run(
        OperationType::ClearingOutside,
        d,
        vec![rect(0.0, 0.0, 60.0, 50.0)],
        vec![rect(20.0, 15.0, 40.0, 35.0)],
    );
    assert_common(&res);
    let expected = 60.0 * 50.0 - 20.0 * 20.0 - 4.0 * corner_loss(r);
    let got = cleared(&res);
    assert!(
        (got - expected).abs() / expected < 0.01,
        "cleared {got} vs {expected}"
    );
    let bounds = (stock.0 + r, stock.1 + r, stock.2 - r, stock.3 - r);
    for p in cut_points(&res) {
        assert!(
            inside(p, bounds, EPS),
            "cut point {p:?} outside the stock bounds"
        );
        let dx = (block.0 - p.0).max(p.0 - block.2).max(0.0);
        let dy = (block.1 - p.1).max(p.1 - block.3).max(0.0);
        assert!(dx.hypot(dy) >= r - EPS, "cut point {p:?} gouges the block");
    }
}

#[test]
fn narrow_slot() {
    let (d, r) = (6.0, 3.0);
    let slot = (0.0, 0.0, 40.0, 8.0);
    let res = run(
        OperationType::ClearingInside,
        d,
        vec![rect(0.0, 0.0, 40.0, 8.0)],
        vec![rect(0.0, 0.0, 40.0, 8.0)],
    );
    assert_common(&res);
    let expected = 40.0 * 8.0 - 4.0 * corner_loss(r);
    let got = cleared(&res);
    assert!(
        (got - expected).abs() / expected < 0.02,
        "cleared {got} vs {expected}"
    );
    let bounds = (slot.0 + r, slot.1 + r, slot.2 - r, slot.3 - r);
    for p in cut_points(&res) {
        assert!(
            inside(p, bounds, EPS),
            "cut point {p:?} outside the slot bounds"
        );
    }
}
