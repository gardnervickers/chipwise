use std::fmt::Write;

use crate::{Confidence, Diff, FitStatus, HoleEnd, Location, MouthKind, Report, Verdict};

fn location(location: &Location) -> String {
    let [x, y, z] = location.xyz_mm;
    format!("({x}, {y}, {z}) faces {:?}", location.face_ids)
}

/// Render a compact shop-floor view of the versioned report.
pub fn report_text(report: &Report) -> String {
    let status = match report.summary.verdict {
        Verdict::Ok => "OK",
        Verdict::Warnings => "WARNINGS",
        Verdict::Blockers => "BLOCKERS",
    };
    let mut out = format!("{} — {}\n", report.source, status);
    for finding in &report.summary.findings {
        writeln!(out, "- {finding}").unwrap();
    }
    let health = &report.health;
    let [x, y, z] = health.bbox.size_mm;
    writeln!(
        out,
        "\nImport and health\n  {x} × {y} × {z} mm · {} solid(s) · closed {} · manifold {}",
        health.solid_count, health.closed, health.manifold
    )
    .unwrap();
    if let Some(factor) = health.units.mm_per_step_unit {
        writeln!(
            out,
            "  STEP units {} ({factor} mm per unit)",
            health.units.declared.as_deref().unwrap_or("unresolved")
        )
        .unwrap();
    }
    if let Some(volume) = health.volume_mm3 {
        writeln!(out, "  Volume {volume} mm³").unwrap();
    }
    for f in &report.findings {
        writeln!(out, "  {} [{}]", f.message, location(&f.evidence.location)).unwrap();
    }
    writeln!(out, "\nInside corners and pocket depth").unwrap();
    for (label, corners) in [
        ("Vertical", &report.corners.vertical),
        ("Floor", &report.corners.floor),
    ] {
        if corners.is_empty() {
            writeln!(out, "  {label}: none measured").unwrap();
        }
        for corner in corners {
            let at = location(&corner.evidence.location);
            if let Some(note) = &corner.note {
                writeln!(out, "  {label} R0 · {at} · {note}").unwrap();
            } else {
                writeln!(
                    out,
                    "  {label} R{} mm · cutter ≤{} mm · {at}",
                    corner.radius_mm, corner.max_tool_diameter_mm
                )
                .unwrap();
            }
        }
    }
    if let Some(pocket) = &report.deepest_pocket {
        writeln!(
            out,
            "  Deepest pocket {} mm deep × {} mm wide from {} · L/D {} · {}",
            pocket.depth_mm,
            pocket.opening_width_mm,
            pocket.direction.label(),
            pocket.depth_to_width,
            location(&pocket.evidence.location)
        )
        .unwrap();
    }
    writeln!(out, "\nSampled thickness").unwrap();
    for (kind, m, limit) in [
        (
            "Wall",
            &report.thickness.wall,
            report.thickness.thin_wall_below_mm,
        ),
        (
            "Floor",
            &report.thickness.floor,
            report.thickness.thin_floor_below_mm,
        ),
    ] {
        match m {
            Some(m) => writeln!(
                out,
                "  {kind} {} mm (warning below {limit} mm) · {}",
                m.value_mm,
                location(&m.evidence.location)
            ),
            None => writeln!(out, "  {kind} unavailable"),
        }
        .unwrap();
    }
    writeln!(out, "\nHoles and circular pockets").unwrap();
    if report.holes.is_empty() {
        writeln!(out, "  None recognised.").unwrap();
    }
    for h in &report.holes {
        let end = match h.end {
            HoleEnd::Through => "through",
            HoleEnd::Blind => "blind",
            HoleEnd::Unknown => "unknown bottom",
        };
        writeln!(
            out,
            "  {} × Ø{} mm, {} mm deep, {} · axis {:?}{}",
            h.count,
            h.diameter_mm,
            h.depth_mm,
            end,
            h.axis_into_part,
            if h.circular_pocket {
                " · circular pocket"
            } else {
                ""
            }
        )
        .unwrap();
        for m in &h.mouth {
            let kind = match m.kind {
                MouthKind::Counterbore => "counterbore",
                MouthKind::Spotface => "spotface",
                MouthKind::Countersink => "countersink",
                MouthKind::Chamfer => "chamfer",
            };
            write!(out, "    {kind} Ø{} × {} mm", m.diameter_mm, m.depth_mm).unwrap();
            if let Some(a) = m.included_angle_deg {
                write!(out, " · {a}° included").unwrap();
            }
            out.push('\n');
        }
        if let Some(guess) = &h.thread_guess {
            let uncertain = if guess.confidence == Confidence::High {
                ""
            } else {
                "?"
            };
            writeln!(out, "    {}{uncertain} {}", guess.designation, guess.note).unwrap();
        }
        if let Some(hint) = &h.fit_hint {
            writeln!(out, "    {hint}").unwrap();
        }
        for p in &h.positions {
            writeln!(out, "    {}", location(&p.evidence.location)).unwrap();
        }
    }
    writeln!(out, "\nReach and setups").unwrap();
    for cov in &report.reachability.directions {
        writeln!(
            out,
            "  {} {:>6.2}% · {} full faces, {} partial",
            cov.direction.label(),
            cov.reachable_percent,
            cov.reachable_face_ids.len(),
            cov.partially_reachable_face_ids.len()
        )
        .unwrap();
    }
    writeln!(out, "  {}", report.setup.first.reason).unwrap();
    if let Some(second) = &report.setup.second {
        writeln!(
            out,
            "  {} Newly covered faces {:?}",
            second.reason, second.covers_face_ids
        )
        .unwrap();
    }
    for undercut in &report.reachability.undercut_faces {
        writeln!(out, "  No six-direction access at {}", location(undercut)).unwrap();
    }
    writeln!(out, "\nTool fit").unwrap();
    for (f, t) in report.features.iter().zip(&report.tool_fits) {
        let status = match t.status {
            FitStatus::Fits => "fits",
            FitStatus::NoTool => "no tool",
            FitStatus::NeedsReview => "review",
            FitStatus::NotChecked => "unchecked",
        };
        writeln!(
            out,
            "  {} {} · {status}{} · {}",
            f.kind.label(),
            location(&f.evidence.location),
            t.best_tool_id
                .as_deref()
                .map_or(String::new(), |id| format!(" ({id})")),
            t.note
        )
        .unwrap();
        for fit in &t.mouth_fits {
            writeln!(
                out,
                "    Ø{} × {} mm mouth · {}",
                fit.mouth.diameter_mm,
                fit.mouth.depth_mm,
                fit.best_tool_id.as_deref().unwrap_or("no tool")
            )
            .unwrap();
        }
    }
    out
}

/// Render feature changes and overall dimensional deltas.
pub fn diff_text(diff: &Diff) -> String {
    let mut out = format!(
        "{} → {}\n{} added · {} removed · {} changed · {} unchanged\n",
        diff.before,
        diff.after,
        diff.added.len(),
        diff.removed.len(),
        diff.changed.len(),
        diff.unchanged.len()
    );
    writeln!(
        out,
        "Bounding box size delta {:?} mm",
        diff.bbox_delta.size_mm
    )
    .unwrap();
    if let Some(volume) = diff.volume_delta_mm3 {
        writeln!(out, "Volume delta {volume} mm³").unwrap();
    }
    for (verb, features) in [("Added", &diff.added), ("Removed", &diff.removed)] {
        for f in features {
            writeln!(
                out,
                "{verb} {} at {}",
                f.kind.label(),
                location(&f.evidence.location)
            )
            .unwrap();
        }
    }
    for change in &diff.changed {
        write!(
            out,
            "Changed {} at {} · {}",
            change.after.kind.label(),
            location(&change.after.evidence.location),
            change.fields.join(", ")
        )
        .unwrap();
        let a = &change.before.dimensions;
        let b = &change.after.dimensions;
        for (label, old, new) in [
            ("diameter", a.diameter_mm, b.diameter_mm),
            ("depth", a.depth_mm, b.depth_mm),
            ("radius", a.radius_mm, b.radius_mm),
            ("width", a.width_mm, b.width_mm),
            ("length", a.length_mm, b.length_mm),
        ] {
            if old != new
                && let (Some(old), Some(new)) = (old, new)
            {
                write!(out, " · {label} {old} → {new} mm").unwrap();
            }
        }
        if change.before.evidence.location.xyz_mm != change.after.evidence.location.xyz_mm {
            write!(
                out,
                " · moved from {}",
                location(&change.before.evidence.location)
            )
            .unwrap();
        }
        out.push('\n');
    }
    out
}
