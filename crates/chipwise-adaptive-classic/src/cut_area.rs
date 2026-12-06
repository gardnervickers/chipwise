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
// (Adaptive2d::CalcCutArea).

use clipper2_rust::{Point64, PointD};
use std::f64::consts::PI;

use crate::cleared_area::ClearedArea;
use crate::cpp_sort::cpp_sort;
use crate::utils::{
    BoundBox, circle2_circle_intersect, cmax, cmin, distance_sqrd, line2_circle_intersect, p64, pd,
};
use crate::{Adaptive2d, NTOL};

impl Adaptive2d {
    /// Algorithm to compute area inside circle c2 but outside circle c1 and polygons
    /// clearedArea. Returns `(totalArea, conventionalArea)`. See the long comment above
    /// `Adaptive2d::CalcCutArea` upstream for the method (vertical-line sweep over the
    /// x-coordinates of interest after rotating c1->c2 to point up).
    pub(crate) fn calc_cut_area(
        &self,
        mut c1: Point64,
        mut c2: Point64,
        cleared_area: &mut ClearedArea,
    ) -> (f64, f64) {
        let tool_radius_scaled = self.tool_radius_scaled;
        let r = tool_radius_scaled as f64;
        let dist = distance_sqrd(&c1, &c2).sqrt();
        if dist < NTOL {
            return (0.0, 0.0);
        }

        // 0) Extract from clearedArea a set of polygons close enough to potentially affect
        // the bounded area
        let mut polygons: Vec<Vec<PointD>> = Vec::new();
        let mut inters: Vec<PointD> = Vec::new(); // temporary, to hold intersection results
        let c2_bb = BoundBox::from_circle(&c2, tool_radius_scaled);
        // get curves from slightly enlarged region that will cover all points tested in
        // this iteration
        let use_c2 = dist > (2 * tool_radius_scaled) as f64;
        let cleared_bounded = cleared_area.get_bounded_cleared_area_clipped(
            if use_c2 { &c2 } else { &c1 },
            (tool_radius_scaled + if use_c2 { 0 } else { dist as i32 as i64 } + 4) as i32,
        );

        for path in cleared_bounded {
            if path.is_empty() {
                continue;
            }

            // bound box check
            let mut path_bb = BoundBox::from_point(&path[0]);
            for pt in path {
                path_bb.add_point(pt);
            }
            if !path_bb.collides_with(&c2_bb) {
                continue; // this path cannot colide with tool
            }

            let polygon: Vec<PointD> = path.iter().map(|p| pd(p.x as f64, p.y as f64)).collect();
            polygons.push(polygon);
        }

        // 0.5) Rotate all geometry so the vector from c1 to c2 points up (y+)
        {
            let angle = PI / 2.0 - chipwise_trig::atan2((c2.y - c1.y) as f64, (c2.x - c1.x) as f64);
            let ca = chipwise_trig::cos(angle);
            let sa = chipwise_trig::sin(angle);
            c1 = p64(
                (ca * c1.x as f64 - sa * c1.y as f64) as i64,
                (sa * c1.x as f64 + ca * c1.y as f64) as i64,
            );
            c2 = p64(
                (ca * c2.x as f64 - sa * c2.y as f64) as i64,
                (sa * c2.x as f64 + ca * c2.y as f64) as i64,
            );
            for pgon in polygons.iter_mut() {
                for p in pgon.iter_mut() {
                    *p = pd(ca * p.x - sa * p.y, sa * p.x + ca * p.y);
                }
            }
        }

        // 1) Find all x-coordinates of interest:
        let mut xs: Vec<f64> = Vec::new();
        for polygon in &polygons {
            // 1.a) All polygon vertices
            for p in polygon {
                xs.push(p.x);
            }

            // 1.b) Intersection of all polygons with c1
            // 1.c) Intersection of all polygons with c2
            for i in 0..polygon.len() {
                let p0 = &polygon[i];
                let p1 = &polygon[(i + 1) % polygon.len()];
                if line2_circle_intersect(&c1, r, p0, p1, &mut inters, true) {
                    for p in &inters {
                        xs.push(p.x);
                    }
                }
                if line2_circle_intersect(&c2, r, p0, p1, &mut inters, true) {
                    for p in &inters {
                        xs.push(p.x);
                    }
                }
            }
        }

        // 1.e) Compute intersection points between c1 and c2
        {
            let mut res = (pd(0.0, 0.0), pd(0.0, 0.0));
            if circle2_circle_intersect(&c1, &c2, r, &mut res) {
                xs.push(res.0.x);
                xs.push(res.1.x);
            }
        }

        // 1.f) Add c1's and c2's vertical tangents to the list
        xs.push(c1.x as f64 - r);
        xs.push(c1.x as f64 + r);

        let xmin = c2.x as f64 - r;
        let xmax = c2.x as f64 + r;
        xs.push(xmin);
        xs.push(xmax);

        // 1.g) x=c2.X
        xs.push(c2.x as f64);

        // 2) Sort these x-coordinates. Discard all values before c2-r or after c2+r
        {
            xs.retain(|&x| xmin <= x && x <= xmax);
            cpp_sort(&mut xs, |a, b| a < b);
        }

        let interp_x = |p0: &PointD, p1: &PointD, x: f64| -> f64 {
            let interp = (x - p0.x) / (p1.x - p0.x);
            (p1.y * interp) + (p0.y * (1.0 - interp))
        };

        // 3) For each non-empty range in x, construct a vertical line through its midpoint
        let circles = [pd(c2.x as f64, c2.y as f64), pd(c1.x as f64, c1.y as f64)];
        let r_sq = (tool_radius_scaled * tool_radius_scaled) as f64;
        let r_sq_half = ((tool_radius_scaled * tool_radius_scaled) / 2) as f64;
        let mut area = 0.0;
        let mut conventional_area = 0.0;
        let mut ys: Vec<(f64, usize, usize)> = Vec::new();
        let mut outside: Vec<bool> = Vec::with_capacity(polygons.len() + circles.len());
        let mut ix = 0usize;
        while ix + 1 < xs.len() {
            let x0 = xs[ix];
            let x1 = xs[ix + 1];
            ix += 1;
            if x0 == x1 {
                continue;
            }
            let xtest = (x0 + x1) / 2.0;

            // 3.a) intersection point(s) between the line and each polygon and circle
            // y, polygon index (or polygons.size() + circle index), edge index (or 0/1 for
            // top/bottom half)
            ys.clear();

            for (ipolygon, polygon) in polygons.iter().enumerate() {
                for iedge in 0..polygon.len() {
                    let p0 = &polygon[iedge];
                    let p1 = &polygon[(iedge + 1) % polygon.len()];
                    // note: we skip if the edge is vertical, p0.x == p1.x == xtest
                    if cmin(p0.x, p1.x) < xtest && cmax(p0.x, p1.x) > xtest {
                        let y = interp_x(p0, p1, xtest);
                        ys.push((y, ipolygon, iedge));
                    }
                }
            }

            for (icircle, c) in circles.iter().enumerate() {
                let dx = (xtest - c.x).abs();
                if dx < r {
                    // skip tangent; xtest can't be a tangent anyway
                    let dy = (r_sq - (dx * dx)).sqrt();
                    ys.push((c.y + dy, polygons.len() + icircle, 0));
                    ys.push((c.y - dy, polygons.len() + icircle, 1));
                }
            }

            // 3.b) Sort these intersection on their y-coordinate.
            cpp_sort(&mut ys, |a, b| a.0 < b.0);

            // 3.c) Loop over y-coordinates. Init (i.e. y=-inf): outsideCount = 1 (outside c2
            // and inside all other shapes)
            outside.clear();
            for i in 0..polygons.len() + circles.len() {
                outside.push(i == polygons.len()); // poly_0, ..., poly_n-1, c2, c1
            }
            let mut outside_count: i32 = 1;
            for &(_, ishape, ipart) in ys.iter() {
                let prev_outside = outside[ishape];
                let prev_count = outside_count;
                outside[ishape] = !outside[ishape];
                outside_count += if prev_outside { -1 } else { 1 };

                // Sign: integral(exitY - entranceY) = -integral(entranceY - 0) + integral(exitY - 0)
                let entrance_exit_sign = if prev_outside { -1.0 } else { 1.0 };

                if outside_count == 0 || prev_count == 0 {
                    if ishape < polygons.len() {
                        // crossed a polygon
                        let polygon = &polygons[ishape];
                        let p0 = &polygon[ipart];
                        let p1 = &polygon[(ipart + 1) % polygon.len()];
                        let y0 = interp_x(p0, p1, x0);
                        let y1 = interp_x(p0, p1, x1);
                        let new_area = (y0 + y1) / 2.0 * (x1 - x0);
                        area += entrance_exit_sign * new_area;
                        if xtest < c2.x as f64 {
                            conventional_area += entrance_exit_sign * new_area;
                        }
                    } else {
                        // crossed a circle
                        let c = circles[ishape - polygons.len()];
                        let circle_sign = if ipart == 0 { 1.0 } else { -1.0 };

                        // first, compute area of sector - area of triangle = area of segment
                        // clamp is required only because of floating point rounding errors
                        let clamp = |a: f64| cmax(-1.0, cmin(1.0, a));
                        let phi0 = chipwise_trig::acos(clamp((x0 - c.x) / r)) * circle_sign;
                        let phi1 = chipwise_trig::acos(clamp((x1 - c.x) / r)) * circle_sign;
                        let area_sector = r_sq_half * (phi1 - phi0).abs();

                        let y0 = c.y + circle_sign * (r_sq - (x0 - c.x) * (x0 - c.x)).sqrt();
                        let y1 = c.y + circle_sign * (r_sq - (x1 - c.x) * (x1 - c.x)).sqrt();
                        let tbase = ((x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0)).sqrt();
                        let tmidx = (x0 + x1) / 2.0;
                        let tmidy = (y0 + y1) / 2.0;
                        let th = (((tmidx - c.x) * (tmidx - c.x))
                            + ((tmidy - c.y) * (tmidy - c.y)))
                            .sqrt();
                        let area_triangle = tbase * th / 2.0;
                        let area_segment = area_sector - area_triangle;

                        // then add on trapezoid between the segment and 0
                        let area_trapezoid = (x1 - x0) * (y0 + y1) / 2.0;
                        let new_area = (circle_sign * area_segment) + area_trapezoid;
                        area += entrance_exit_sign * new_area;
                        if xtest < c2.x as f64 {
                            conventional_area += entrance_exit_sign * new_area;
                        }
                    }
                }
            }
        }

        (area, conventional_area)
    }
}
