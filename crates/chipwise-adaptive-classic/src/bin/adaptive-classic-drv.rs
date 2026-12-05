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

// Translated to Rust for Chipwise: command-line driver for the FreeCAD
// src/Mod/CAM/libarea/Adaptive.cpp translation (not part of upstream).
//
// usage: adaptive-classic-drv [options] <input.txt>
//
// Input: first line `TOOL_DIAMETER STEPOVER_FRACTION TOLERANCE STOCK_TO_LEAVE OP X`,
// where OP is the OperationType value and X != 0 enables finishingProfile (as in the
// earlier reference driver). Then `S n x y ...` (stock rings), `P n x y ...` (path rings)
// and optionally `C n x y ...` (already cleared rings).
//
// Options (defaults are the upstream Adaptive2d defaults):
//   --force-inside-out 0|1        (default 1)
//   --finishing-profile 0|1       (overrides X)
//   --keep-tool-down-ratio R      (default 3)
//   --helix-target-diameter D     (default 0 = tool diameter)
//   --helix-min-diameter D        (default 0 = tool diameter / 8)
//
// Output (stdout): {"ms":..,"regions":[{"helix":[x,y],"start":[x,y],"flags":[7 ints],
// "cleared_area":a,"return_motion_type":t,"paths":[{"t":type,"p":[[x,y],...]},...]}]}
// with the flags in upstream declaration order: StartPointNotFound, LeadPathFailed,
// UnexpectedRotateIterations, TooManyFailedEngagements, UnclearedAreaRemains,
// FailedToSetUpFinishingPass, FinishingLeadInFailed.

use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::Instant;

use chipwise_adaptive_classic::{Adaptive2d, DPaths, OperationType, TPaths};

fn num(out: &mut String, v: f64) {
    if v.is_finite() {
        // shortest representation that round-trips
        let _ = write!(out, "{v:?}");
    } else {
        out.push_str("null");
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("adaptive-classic-drv: {msg}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut input: Option<String> = None;
    let mut force_inside_out: Option<bool> = None;
    let mut finishing_profile: Option<bool> = None;
    let mut keep_tool_down: Option<f64> = None;
    let mut helix_target: Option<f64> = None;
    let mut helix_min: Option<f64> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let mut val = || -> Option<String> {
            i += 1;
            args.get(i).cloned()
        };
        match a.as_str() {
            "--force-inside-out" => force_inside_out = val().map(|v| v != "0"),
            "--finishing-profile" => finishing_profile = val().map(|v| v != "0"),
            "--keep-tool-down-ratio" => keep_tool_down = val().and_then(|v| v.parse().ok()),
            "--helix-target-diameter" => helix_target = val().and_then(|v| v.parse().ok()),
            "--helix-min-diameter" => helix_min = val().and_then(|v| v.parse().ok()),
            _ if a.starts_with("--") => return fail(&format!("unknown option {a}")),
            _ => input = Some(a.clone()),
        }
        i += 1;
    }
    let Some(input) = input else {
        return fail("usage: adaptive-classic-drv [options] <input.txt>");
    };
    let text = match std::fs::read_to_string(&input) {
        Ok(t) => t,
        Err(e) => return fail(&format!("cannot read {input}: {e}")),
    };

    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let Some(header) = lines.next() else {
        return fail("empty input");
    };
    let h: Vec<f64> = header
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    if h.len() < 6 {
        return fail("header needs 6 fields");
    }
    let mut a = Adaptive2d::new();
    a.tool_diameter = h[0];
    a.step_over_factor = h[1];
    a.tolerance = h[2];
    a.stock_to_leave = h[3];
    let Some(op) = OperationType::from_i32(h[4] as i32) else {
        return fail("bad operation type");
    };
    a.op_type = op;
    a.finishing_profile = h[5] as i32 != 0;
    if let Some(v) = force_inside_out {
        a.force_inside_out = v;
    }
    if let Some(v) = finishing_profile {
        a.finishing_profile = v;
    }
    if let Some(v) = keep_tool_down {
        a.keep_tool_down_dist_ratio = v;
    }
    if let Some(v) = helix_target {
        a.helix_ramp_target_diameter = v;
    }
    if let Some(v) = helix_min {
        a.helix_ramp_min_diameter = v;
    }

    let mut stock = DPaths::new();
    let mut paths = DPaths::new();
    let mut cleared = DPaths::new();
    for line in lines {
        let mut tok = line.split_whitespace();
        let tag = tok.next().unwrap_or("");
        let n: usize = tok.next().and_then(|t| t.parse().ok()).unwrap_or(0);
        let vals: Vec<f64> = tok.filter_map(|t| t.parse().ok()).collect();
        if vals.len() < 2 * n {
            return fail(&format!("ring with {n} points has {} numbers", vals.len()));
        }
        let ring: Vec<(f64, f64)> = (0..n).map(|k| (vals[2 * k], vals[2 * k + 1])).collect();
        match tag {
            "S" => stock.push(ring),
            "P" => paths.push(ring),
            "C" => cleared.push(ring),
            _ => return fail(&format!("unknown ring tag {tag}")),
        }
    }

    let t0 = Instant::now();
    let mut cb = |_: &TPaths| false;
    let results = a.execute(&stock, &paths, &cleared, &mut cb);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut out = String::new();
    out.push_str("{\"ms\":");
    num(&mut out, ms);
    out.push_str(",\"regions\":[");
    for (ri, r) in results.iter().enumerate() {
        if ri > 0 {
            out.push(',');
        }
        out.push_str("{\"helix\":[");
        num(&mut out, r.helix_center_point.0);
        out.push(',');
        num(&mut out, r.helix_center_point.1);
        out.push_str("],\"start\":[");
        num(&mut out, r.start_point.0);
        out.push(',');
        num(&mut out, r.start_point.1);
        out.push_str("],\"flags\":[");
        for (k, f) in r.flags().iter().enumerate() {
            if k > 0 {
                out.push(',');
            }
            out.push(if *f { '1' } else { '0' });
        }
        out.push_str("],\"cleared_area\":");
        num(&mut out, r.cleared_area);
        let _ = write!(out, ",\"return_motion_type\":{}", r.return_motion_type);
        out.push_str(",\"paths\":[");
        for (pi, p) in r.adaptive_paths.iter().enumerate() {
            if pi > 0 {
                out.push(',');
            }
            let _ = write!(out, "{{\"t\":{},\"p\":[", p.0);
            for (k, pt) in p.1.iter().enumerate() {
                if k > 0 {
                    out.push(',');
                }
                out.push('[');
                num(&mut out, pt.0);
                out.push(',');
                num(&mut out, pt.1);
                out.push(']');
            }
            out.push_str("]}");
        }
        out.push_str("]}");
    }
    out.push_str("]}\n");
    print!("{out}");
    ExitCode::SUCCESS
}
