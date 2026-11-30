use crate::ResultData;
use crate::eval::Evaluation;
use crate::problem::{ChartProblem, Domain, Kind, Path, Point, Region};
use std::fmt::Write;

const COLORS: [&str; 9] = [
    "#bac5d4", "#3989be", "#277f75", "#35a84b", "#dca118", "#d4592f", "#971f3c", "#21375a",
    "#a23bbd",
];
const CUT_BINS: [&str; 7] = [
    "air",
    "<75%",
    "75–90%",
    "90–110%",
    "110–135%",
    "135–200%",
    ">200%",
];

fn bucket(kind: Kind, engagement: Option<f64>, target: f64) -> usize {
    match kind {
        Kind::Entry => 7,
        Kind::Link => 7,
        Kind::Lift => 8,
        Kind::Cut => {
            let ratio = engagement.unwrap_or(0.) / target;
            [0.001, 0.75, 0.90, 1.10, 1.35, 2.]
                .iter()
                .position(|&v| ratio < v)
                .unwrap_or(6)
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn region_svg(svg: &mut String, p: &ChartProblem, region: &Region, stroke: &str, fill: &str) {
    let [[_, y0], [_, y1]] = p.bounds();
    for [a, b] in &region.bands {
        write!(svg, r#"<rect x="{a:.3}" y="{y0:.3}" width="{:.3}" height="{:.3}" fill="{fill}"/><path d="M{a:.3},{y0:.3}V{y1:.3}M{b:.3},{y0:.3}V{y1:.3}" stroke="{stroke}"/>"#, b-a, y1-y0).unwrap();
    }
    for polygon in &region.polygons {
        let Some(&anchor) = polygon.outer.first() else {
            continue;
        };
        let shifts: Vec<_> = match p.domain {
            Domain::Plane => vec![0.],
            Domain::Periodic { period } => {
                let shift = ((y0 - anchor[1]) / period).ceil() * period;
                vec![shift - period, shift, shift + period]
            }
        };
        for shift in shifts {
            write!(
                svg,
                r#"<path fill-rule="evenodd" fill="{fill}" stroke="{stroke}" d=""#
            )
            .unwrap();
            for points in std::iter::once(&polygon.outer).chain(&polygon.holes) {
                for (i, q) in points.iter().enumerate() {
                    let marker = if i == 0 { "M" } else { "L" };
                    write!(svg, "{marker}{:.2},{:.2}", q[0], q[1] + shift).unwrap();
                }
                svg.push('Z');
            }
            svg.push_str("\"/>");
        }
    }
}

fn wrapped_segment(p: &ChartProblem, a: Point, b: Point) -> Vec<(Point, Point)> {
    let Domain::Periodic { period } = p.domain else {
        return vec![(a, b)];
    };
    let y0 = p.chart_origin;
    let y1 = y0 + period;
    let shift = ((a[1] - y0) / period).floor() * period;
    let a = [a[0], a[1] - shift];
    let b = [b[0], b[1] - shift];
    if (y0..=y1).contains(&b[1]) {
        return vec![(a, b)];
    }
    let boundary = if b[1] < y0 { y0 } else { y1 };
    let jump = if b[1] < y0 { period } else { -period };
    let x = a[0] + (b[0] - a[0]) * (boundary - a[1]) / (b[1] - a[1]);
    vec![
        (a, [x, boundary]),
        ([x, boundary + jump], [b[0], b[1] + jump]),
    ]
}

/// Display only. Snap and decimate route vertices to a bounded pixel lattice.
/// Intervening chord pixels preserve orientation and join adjacent runs.
fn mark_segment(a: [i32; 2], b: [i32; 2], mut set: impl FnMut(i32, i32)) {
    let [mut x, mut y] = a;
    let [ex, ey] = b;
    let (dx, dy) = ((ex - x).abs(), -(ey - y).abs());
    let (sx, sy) = ((ex - x).signum(), (ey - y).signum());
    let mut err = dx + dy;
    loop {
        set(x, y);
        if (x, y) == (ex, ey) {
            break;
        }
        let e = 2 * err;
        if e >= dy {
            err += dy;
            x += sx;
        }
        if e <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn display_grid(p: &ChartProblem, pixels: usize) -> (Point, f64, [usize; 2]) {
    let [lo, hi] = p.bounds();
    let extent = [(hi[0] - lo[0]).max(0.1), (hi[1] - lo[1]).max(0.1)];
    let h = extent[0].max(extent[1]) / (pixels - 1) as f64;
    (lo, h, extent.map(|e| (e / h).round() as usize + 1))
}

fn moves_svg(svg: &mut String, p: &ChartProblem, path: &Path, eval: &Evaluation, pixels: usize) {
    let Some(mut prev) = path.start else { return };
    let ([x0, y0], h, [cols, rows]) = display_grid(p, pixels);
    let key = |q: Point| {
        [
            ((q[0] - x0) / h).round().clamp(0., (cols - 1) as f64) as i32,
            ((q[1] - y0) / h).round().clamp(0., (rows - 1) as f64) as i32,
        ]
    };
    let mut field = vec![0_u8; cols * rows];
    let mut lifts = vec![false; cols * rows];
    for (i, m) in path.moves.iter().enumerate() {
        if m.kind == Kind::Lift {
            let mut q = p.domain.wrap([m.to[0], m.to[1] - p.chart_origin]);
            q[1] += p.chart_origin;
            let [x, y] = key(q);
            lifts[y as usize * cols + x as usize] = true;
        } else {
            let priority = match m.kind {
                Kind::Cut => {
                    3 + bucket(
                        Kind::Cut,
                        eval.engagement.get(i).copied().flatten(),
                        p.target_deg,
                    ) as u8
                }
                Kind::Link => 1,
                _ => 2,
            };
            for (a, b) in wrapped_segment(p, prev, m.to) {
                mark_segment(key(a), key(b), |x, y| {
                    let pixel = &mut field[y as usize * cols + x as usize];
                    *pixel = (*pixel).max(priority);
                });
            }
        }
        prev = m.to;
    }
    let mut runs: [String; 9] = std::array::from_fn(|_| String::new());
    for (y, row) in field.chunks_exact(cols).enumerate() {
        let mut x = 0;
        while x < cols {
            let v = row[x];
            let end = x + row[x..]
                .iter()
                .position(|&cell| cell != v)
                .unwrap_or(cols - x);
            if v > 0 {
                write!(&mut runs[(v - 1) as usize], "M{x} {y}h{}", end - x).unwrap();
            }
            x = end;
        }
    }
    write!(svg, r#"<g transform="translate({:.3} {y0:.3}) scale({h:.5})" stroke-linecap="butt" fill="none">"#, x0-h/2.).unwrap();
    for (i, run) in runs.iter().enumerate() {
        if run.is_empty() {
            continue;
        }
        let color = match i {
            0 => "#5c516d",
            1 => COLORS[7],
            _ => COLORS[i - 2],
        };
        write!(
            svg,
            r#"<path stroke="{color}" stroke-width="0.78" d="{run}"/>"#
        )
        .unwrap();
    }
    let mut marks = String::new();
    for (i, &mark) in lifts.iter().enumerate() {
        if mark {
            let x = i % cols;
            let y = i / cols;
            write!(marks, "M{x} {y}m0 -1v2m-1 -1h2").unwrap();
        }
    }
    if !marks.is_empty() {
        write!(
            svg,
            r#"<path stroke="{}" stroke-width=".48" d="{marks}"/>"#,
            COLORS[8]
        )
        .unwrap();
    }
    svg.push_str("</g>");
}

pub(crate) fn svg<'a>(
    case: &str,
    variant: &str,
    target: f64,
    levels: impl Iterator<Item = (&'a ChartProblem, &'a Path, &'a Evaluation)>,
) -> String {
    let levels: Vec<_> = levels.collect();
    for pixels in [144, 112, 88, 64] {
        let plot = svg_at(case, variant, target, &levels, pixels);
        if plot.len() <= 64_000 || pixels == 64 {
            return plot;
        }
    }
    unreachable!()
}

fn svg_at(
    case: &str,
    variant: &str,
    target: f64,
    levels: &[(&ChartProblem, &Path, &Evaluation)],
    pixels: usize,
) -> String {
    let columns = levels.len().clamp(1, 3);
    let panel_width = 450;
    let panel_height = 460;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}" font-family="system-ui,sans-serif" fill="#1c3045">
<rect width="100%" height="100%" fill="#fafcfe"/>
<text x="14" y="26" font-size="20">{} · {} · {target}°</text>
"##,
        (columns * panel_width).max(625),
        80 + levels.len().div_ceil(columns) * panel_height,
        escape(case),
        escape(variant),
    );
    for (i, (color, label)) in COLORS
        .iter()
        .zip(CUT_BINS.into_iter().chain(["entry", "lift"]))
        .enumerate()
    {
        let x = 14 + i * 66;
        write!(svg, r#"<circle cx="{x}" cy="48" r="3" fill="{color}"/><text x="{}" y="52" font-size="10">{}</text>"#, x+6, escape(label)).unwrap();
    }
    for (i, (p, path, eval)) in levels.iter().enumerate() {
        let x = i % columns * panel_width + 12;
        let y = i / columns * panel_height + 72;
        let [[xl, yl], [xr, yr]] = p.bounds();
        if ![xl, yl, xr, yr].iter().all(|v| v.is_finite()) {
            continue;
        }
        let level = match p.domain {
            Domain::Plane => format!("Z = {:.3} mm", p.level),
            Domain::Periodic { .. } => format!("R = {:.0} mm", p.level),
        };
        let display_h = display_grid(p, pixels).1;
        write!(
            svg,
            r#"<text x="{x}" y="{y}" font-size="12">{level} · {display_h:.2} mm display pitch</text>"#,
        )
        .unwrap();
        if let Some(message) = &path.failure {
            let terse: String = message.chars().take(62).collect();
            write!(svg, r##"<text x="{x}" y="{}" font-size="11" fill="#971f3c"><title>{}</title>{}</text>"##, y+15, escape(message), escape(&terse)).unwrap();
        }
        let dx = (xr - xl).max(0.1);
        let dy = (yr - yl).max(0.1);
        let width = panel_width - 24;
        let height = panel_height - 44;
        write!(svg, r#"<svg x="{x}" y="{}" width="{width}" height="{height}" viewBox="{} {} {} {}" preserveAspectRatio="xMidYMid meet"><defs><clipPath id="zone{i}"><rect x="{xl}" y="{yl}" width="{dx}" height="{dy}"/></clipPath></defs><g clip-path="url(#zone{i})" stroke-width="0.16" stroke-linecap="round">"#, y+21, xl-0.5, yl-0.5, dx+1., dy+1.).unwrap();
        region_svg(&mut svg, p, &p.region, "#728091", "#eef4fa");
        if matches!(p.domain, Domain::Periodic { .. }) {
            write!(svg, r##"<path d="M{xl},{yl}H{xr}M{xl},{yr}H{xr}" stroke="#476ba1" stroke-dasharray="0.8 0.6"/>"##).unwrap();
        }
        if p.open_entry.is_some() {
            region_svg(&mut svg, p, &p.initial_material, "#a4aebb", "none");
        }
        moves_svg(&mut svg, p, path, eval, pixels);
        svg.push_str("</g></svg>\n");
    }
    svg.push_str("</svg>\n");
    svg
}

fn cases_in_order(results: &[ResultData]) -> impl Iterator<Item = &[ResultData]> {
    results.chunk_by(|a, b| a.case == b.case)
}

fn replays(row: &ResultData) -> impl Iterator<Item = (&'static str, &crate::Metrics)> {
    std::iter::once(("base", &row.base)).chain(row.shell_top.as_ref().map(|m| ("top", m)))
}

fn angle(n: Option<f64>) -> String {
    n.map_or_else(|| "—".into(), |v| format!("{v:.2}"))
}

fn pct(n: Option<f64>) -> String {
    n.map_or_else(|| "—".into(), |v| format!("{:.2}%", v * 100.))
}

fn row_name(row: &ResultData) -> String {
    if row.link_policy == "economical_replay_screened_postpass" {
        format!("{}†", row.variant)
    } else {
        row.variant.clone()
    }
}

fn radius_sources(row: &ResultData, e: &crate::Metrics) -> String {
    if !row.variant.starts_with("raster") {
        return "—".into();
    }
    let r = &e.radius_violation;
    format!(
        "{:.3} / {:.3} / {:.3}",
        r.steering_mm, r.pass_joins_mm, r.recovery_mm
    )
}

fn write_cut_phases(out: &mut String, case: &[ResultData]) {
    out.push_str("\n| Raster kernel | Replay | Cut phase | Cut mm | Max ° | P95 ° | MAE ° | >110% | Air |\n|---|---|---|---:|---:|---:|---:|---:|---:|\n");
    for row in case.iter().filter(|r| r.variant.starts_with("raster")) {
        for (replay, e) in replays(row) {
            let combined = crate::eval::CutStats {
                cut_mm: e.cut_mm,
                engagement_max_deg: e.engagement_max_deg,
                engagement_p95_deg: e.engagement_p95_deg,
                engagement_mae_deg: e.engagement_mae_deg,
                over_target_fraction: e.over_target_fraction,
                air_cut_fraction: e.air_cut_fraction,
            };
            for (phase, m) in [
                ("Combined", &combined),
                ("Main clearing", &e.main),
                ("Recovery", &e.recovery),
            ] {
                writeln!(
                    out,
                    "| {} | {replay} | {phase} | {:.2} | {} | {} | {} | {} | {} |",
                    row.variant,
                    m.cut_mm,
                    angle(m.engagement_max_deg),
                    angle(m.engagement_p95_deg),
                    angle(m.engagement_mae_deg),
                    pct(m.over_target_fraction),
                    pct(m.air_cut_fraction),
                )
                .unwrap();
            }
        }
    }
}

fn write_front_postpass(out: &mut String, results: &[ResultData]) {
    out.push_str("\n## A† link post-pass\n\nLonger stay-down runs are replaced by lifts only when the original run removes zero stock in both applicable replays. Savings use the local rest-to-rest travel model. The full cycle estimate also includes junction blending. Kernel wall and CPU omit benchmark-side screening and relabeling.\n\n| Case | Kernel | Link runs replaced | Link mm replaced | Lift mm added | Local model saved s | Slower runs kept for stock contact |\n|---|---|---:|---:|---:|---:|---:|\n");
    for row in results
        .iter()
        .filter(|r| r.link_policy == "economical_replay_screened_postpass")
    {
        let stats = || {
            row.levels
                .iter()
                .filter_map(|level| level.front_link_postpass.as_ref())
        };
        writeln!(
            out,
            "| {} | {} | {} | {:.2} | {:.2} | {:.2} | {} |",
            row.case,
            row.variant,
            stats().map(|v| v.replaced_runs).sum::<usize>(),
            stats().map(|v| v.removed_planar_link_mm).sum::<f64>(),
            stats().map(|v| v.added_planar_lift_mm).sum::<f64>(),
            stats().map(|v| v.local_model_saved_s).sum::<f64>(),
            stats().map(|v| v.excluded_contact_runs).sum::<usize>(),
        )
        .unwrap();
    }
}

pub(crate) fn tables(results: &[ResultData]) -> String {
    let mut out = String::from(
        "Angles are length-weighted after entry. Rotary metric variants steer on the shell-top footprint and are replayed at both base and top. The centre envelope is the intersection of base and active clearance. Reachability is independently rasterized from that envelope. Wall and CPU are kernel-only medians. RSS is the worker peak. An asterisk marks a native cap limited to 170°. A† marks the economical, replay-screened A link post-pass. Raster rows use economical links in the planner unless labelled always-stay-down.
",
    );
    for case in cases_in_order(results) {
        writeln!(out, "
## {}

| Kernel | Replay | Aim / native cap ° | Max / P95 / MAE ° | >110% | Air | Slot mm | Reachable left mm² | Outside cut / max depth mm | Cycle s | Wall / CPU s | MiB | Errors | Identical |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|", case[0].case).unwrap();
        for row in case {
            let cap = row.native_cap_deg.map_or_else(
                || "—".into(),
                |v| format!("{v:.0}{}", if row.native_cap_clamped { "*" } else { "" }),
            );
            for (replay, e) in replays(row) {
                writeln!(out, "| {} | {replay} | {:.0} / {cap} | {} / {} / {} | {} | {} | {:.2} | {:.3} | {:.3} / {:.6} | {:.1} | {} / {} | {} | {} | {} |",
                    row_name(row), row.target_deg, angle(e.engagement_max_deg), angle(e.engagement_p95_deg),
                    angle(e.engagement_mae_deg), pct(e.over_target_fraction), pct(e.air_cut_fraction),
                    e.longest_full_slot_mm, e.reachable_leftover_mm2, e.outside_allowed_mm, e.max_outside_allowed_mm, e.estimated_time_s,
                    angle(row.timing.median_wall_s), angle(row.timing.median_cpu_s),
                    angle(row.timing.peak_rss_bytes.map(|n| n as f64 / (1024.*1024.))),
                    row.failures, row.path_bytes_identical.map_or("—", |v| if v { "yes" } else { "no" }),
                ).unwrap();
            }
        }
        writeln!(out, "
| Kernel | Replay | Initial / reachable initial mm² | Left R / U mm² | Remnants R / U | Entry / cut / link / lift mm | Entry H / P / O / R | Entry area mm² / s | Lifts / stays | Min radius mm | Radius violations S / J / R mm | Turns >5° / >30° | Σ abs Δκ mm⁻¹ | Points | Link contact mm / mm² |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|").unwrap();
        for row in case {
            for (replay, e) in replays(row) {
                writeln!(out, "| {} | {replay} | {:.2} / {:.2} | {:.3} / {:.3} | {} / {} | {:.1} / {:.1} / {:.1} / {:.1} | {} / {} / {} / {} | {:.2} / {:.2} | {} / {} | {} | {} | {} / {} | {:.2} | {} | {:.3} / {:.4} |",
                    row_name(row), e.initial_mm2, e.reachable_initial_mm2, e.reachable_leftover_mm2,
                    e.unreachable_leftover_mm2, e.reachable_remnants, e.unreachable_remnants,
                    e.entry_mm, e.cut_mm, e.link_mm, e.lift_mm,
                    e.helix_entries, e.plunge_entries, e.outside_entries, e.ramp_entries,
                    e.entry_removed_mm2, e.entry_time_s, e.lifts, e.stay_down_links,
                    angle(e.min_cut_radius_mm), radius_sources(row, e), e.tangent_over_5, e.tangent_over_30,
                    e.curvature_variation_per_mm, e.point_count, e.link_engaged_mm, e.link_removed_mm2,
                ).unwrap();
            }
        }
        write_cut_phases(&mut out, case);
    }
    write_front_postpass(&mut out, results);
    out.push_str("
R / U means reachable / unreachable. H / P / O / R means helix / plunge / stock-edge / ramp. Link contact is the length of sampled links that removed material followed by the area removed. Radius violation columns S / J / R mean steering / main pass joins / recovery. Each below-limit vertex contributes half of its adjacent cut chord lengths once.
");
    out.push_str("
## Bounded DiskFront calibration

The two best coarse candidates are replayed at full angular and stock resolution. Selection is by closest full-resolution P95, lower cap on a tie. Partial levels remain visible in the failure table.

| Case | Aim ° | Native cap ° | Screen P95 ° | Full-resolution P95 ° | Native errors | Selected |
|---|---:|---:|---:|---:|---:|---|
");
    for row in results {
        for trial in &row.calibration {
            writeln!(
                out,
                "| {} | {:.0} | {:.0} | {} | {} | {} | {} |",
                row.case,
                row.target_deg,
                trial.native_cap_deg,
                angle(trial.screening_p95_deg),
                angle(trial.full_resolution_p95_deg),
                trial.planner_failure_levels,
                row.native_cap_deg == Some(trial.native_cap_deg),
            )
            .unwrap();
        }
    }
    out.push_str(
        "
## Level failures

| Case | Kernel | Level mm | Message |
|---|---|---:|---|
",
    );
    for row in results {
        for level in &row.levels {
            if let Some(message) = &level.status {
                writeln!(
                    out,
                    "| {} | {} | {:.3} | {} |",
                    row.case,
                    row.variant,
                    level.level_mm,
                    message.replace('|', r"\|").replace('\n', " "),
                )
                .unwrap();
            }
        }
    }
    out
}
