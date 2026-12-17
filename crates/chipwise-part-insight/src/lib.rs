//! Import a STEP part and produce a machining report in the part's own coordinate frame.

mod diff;
mod features;
mod geometry;
mod model;
mod placement;
mod setup;
mod text;
mod threads;
mod tools;
mod units;

use std::collections::BTreeSet;
use std::path::Path;

use haecceity::geom::{add, norm, scale, sub};
use specify_core::part::LoadedPart;

pub use diff::{Change, Diff, diff};
pub use geometry::sampled_face_access;
pub use model::*;
pub use placement::load_placed_product;
pub use text::{diff_text, report_text};
pub use threads::{
    inferred_thread_depth, near_nominal_metric, recognize_thread_diameter, recognized_threads,
    standard_tap_drill, thread_size,
};
pub use tools::{Tool, ToolLibrary, ToolType};

/// Shop warning limits. Measurements strictly below a limit get a finding.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub thin_wall_below_mm: f64,
    pub thin_floor_below_mm: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            thin_wall_below_mm: 3.0,
            thin_floor_below_mm: 2.0,
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Input(String),
    Import(String),
    Tools(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input(message) => write!(f, "{message}"),
            Self::Import(message) => write!(f, "STEP import failed: {message}"),
            Self::Tools(message) => write!(f, "Tool library: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// Report on one STEP part, in the file's own coordinates.
pub fn report_file(
    path: &Path,
    library: Option<&ToolLibrary>,
    options: Options,
) -> Result<Report, Error> {
    let file = specify_core::part::File::read(path).map_err(|e| Error::Import(e.to_string()))?;
    let loaded = load_placed_product(&file, None)?;
    report_loaded(&loaded, library, options)
}

/// Report on STEP bytes supplied by an importing application.
pub fn report_bytes(
    source: &str,
    bytes: Vec<u8>,
    library: Option<&ToolLibrary>,
    options: Options,
) -> Result<Report, Error> {
    let file = specify_core::part::File::of_bytes(Path::new(source), bytes)
        .map_err(|e| Error::Import(e.to_string()))?;
    let loaded = load_placed_product(&file, None)?;
    report_loaded(&loaded, library, options)
}

/// Report on an already loaded part, preserving specify-core's face indexing.
pub fn report_loaded(
    loaded: &LoadedPart,
    library: Option<&ToolLibrary>,
    options: Options,
) -> Result<Report, Error> {
    if [options.thin_wall_below_mm, options.thin_floor_below_mm]
        .into_iter()
        .any(|n| !n.is_finite() || n < 0.0)
    {
        return Err(Error::Input(
            "Thin-section limits must be finite and nonnegative.".into(),
        ));
    }
    if let Some(library) = library {
        library.validate().map_err(Error::Tools)?;
    }

    let part = &loaded.part;
    let bounds = part.bounds();
    if bounds.min.iter().chain(&bounds.max).any(|v| !v.is_finite()) {
        return Err(Error::Import("No finite part bounds.".into()));
    }
    let center = bounds.centre();
    let bbox = BoundingBox {
        min_mm: bounds.min.map(rounded),
        max_mm: bounds.max.map(rounded),
        size_mm: sub(bounds.max, bounds.min).map(rounded),
    };
    let mut findings = Vec::new();
    let mut add_finding = |code: &str, severity: Verdict, message: String, evidence: Evidence| {
        findings.push(Finding {
            code: code.into(),
            severity,
            message,
            evidence,
        });
    };
    let model_evidence = Evidence::new(
        center,
        vec![],
        Confidence::High,
        "Millimetre B-rep bounds, solid inventory and edge-use topology from Specify-core's geometry kernel.",
    );
    let (units, uniform_contexts) = units::inspect(loaded.bytes.as_slice(), center, bbox.size_mm);
    if !uniform_contexts {
        add_finding("ambiguous_length_contexts", Verdict::Blockers,
            "The STEP file has ambiguous length contexts. Confirm the scale before using any dimensions.".into(),
            units.evidence.clone());
    } else if units.mm_per_step_unit.is_none() {
        add_finding("unknown_length_unit", Verdict::Blockers,
            "STEP length units could not be resolved. Confirm the scale before using any dimensions.".into(),
            units.evidence.clone());
    } else if units.looks_like_inches && !units.converted_to_mm {
        add_finding(
            "inch_like_envelope",
            Verdict::Warnings,
            "Two or more dimensions land on quarter-inch multiples. Confirm the exported scale."
                .into(),
            Evidence {
                confidence: Confidence::Low,
                ..units.evidence.clone()
            },
        );
    }

    let mut incidence = vec![0; part.edges.len()];
    for face in &part.faces {
        for &(edge, _) in face.loops.iter().flat_map(|l| &l.edges) {
            incidence[edge] += 1;
        }
    }
    let closed = !incidence.is_empty() && incidence.iter().all(|&uses| uses >= 2);
    let solid_count = part.solids.len();
    let manifold = closed
        && incidence.iter().all(|&uses| uses == 2)
        && solid_count > 0
        && part.faces.iter().all(|f| f.solid.is_some())
        && (0..solid_count).all(|s| part.solid_is_valid(s));
    if !manifold {
        let face_ids = incidence
            .iter()
            .enumerate()
            .filter(|(_, uses)| **uses != 2)
            .flat_map(|(id, _)| part.edge_faces()[id].iter().copied())
            .collect();
        add_finding(
            "shell_topology",
            Verdict::Blockers,
            "The shell could not be verified as closed and manifold.".into(),
            Evidence::new(center, face_ids, Confidence::High, &model_evidence.method),
        );
    }
    if solid_count > 1 {
        add_finding(
            "multiple_solids",
            Verdict::Warnings,
            format!(
                "The part contains {solid_count} solids. Confirm which bodies belong in the machining job."
            ),
            model_evidence.clone(),
        );
    }

    let planar_faults: Vec<_> = (0..solid_count)
        .flat_map(|s| part.bad_faces(s).iter().copied())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mesh = geometry::Mesh::new(loaded);
    let analysis = specify_core::api::analyse(loaded).and_then(|a| {
        serde_json::from_value::<features::Analysis>(a)
            .map_err(|e| specify_core::api::Error::Analysis(e.to_string()))
    });
    let analysis = match analysis {
        Ok(analysis) => analysis,
        Err(_) => {
            add_finding(
                "feature_analysis_failed",
                Verdict::Blockers,
                "Feature analysis failed. Only individually measurable faces are available.".into(),
                model_evidence.clone(),
            );
            features::Analysis {
                faces: mesh.fallback_faces(part),
                ..features::Analysis::default()
            }
        }
    };
    let centroids: Vec<_> = analysis.faces.iter().map(|face| face.centroid).collect();
    if let Some(&id) = planar_faults.first() {
        add_finding(
            "planar_loop_fault",
            Verdict::Blockers,
            "A planar face has a crossing or incorrectly oriented trim loop.".into(),
            Evidence::new(
                centroids[id],
                planar_faults.clone(),
                Confidence::High,
                "B-rep planar trim-loop validity check.",
            ),
        );
    }
    if let Some(location) = mesh.first_crossing(loaded) {
        add_finding(
            "possible_self_intersection",
            Verdict::Warnings,
            "Tessellated faces cross. Inspect that location for a self-intersection.".into(),
            Evidence {
                location,
                confidence: Confidence::Medium,
                method: "Proper segment crossing between triangles on non-adjacent B-rep faces."
                    .into(),
            },
        );
    }
    if let Some(&id) = mesh.missing.first() {
        add_finding(
            "tessellation_failed",
            Verdict::Blockers,
            format!(
                "{} faces could not be tessellated. Access and thickness checks are incomplete.",
                mesh.missing.len()
            ),
            Evidence::new(
                centroids[id],
                mesh.missing.clone(),
                Confidence::High,
                "Specify-core face tessellation.",
            ),
        );
    }
    if let Some(&id) = mesh.limited.first() {
        add_finding(
            "tessellation_limited",
            Verdict::Warnings,
            format!(
                "{} faces reached a tessellation limit or dropped folded triangles.",
                mesh.limited.len()
            ),
            Evidence::new(
                centroids[id],
                mesh.limited.clone(),
                Confidence::High,
                "Specify-core face tessellation diagnostics.",
            ),
        );
    }
    let tiny_faces: Vec<_> = analysis
        .faces
        .iter()
        .filter(|face| face.area > 0.0 && face.area < 0.05)
        .map(|face| TinyFace {
            area_mm2: rounded(face.area),
            evidence: Evidence::new(
                face.centroid,
                vec![face.id],
                Confidence::High,
                "Face area below 0.05 mm².",
            ),
        })
        .collect();
    let sliver_edges: Vec<_> = part
        .edges
        .iter()
        .enumerate()
        .filter_map(|(i, edge)| {
            if loaded.unresolved_edges.contains(&i) {
                return None;
            }
            let length: f64 = edge.samples.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
            (length > 1e-7 && length < 0.05).then(|| SliverEdge {
                edge_id: i,
                length: Measurement {
                    value_mm: rounded(length),
                    evidence: Evidence::new(
                        scale(add(edge.start, edge.end), 0.5),
                        part.edge_faces()[i].clone(),
                        Confidence::Medium,
                        "Sampled edge length below 0.05 mm.",
                    ),
                },
            })
        })
        .collect();
    if let Some(face) = tiny_faces.first() {
        add_finding(
            "tiny_faces",
            Verdict::Warnings,
            format!(
                "{} tiny faces may leave small features or slivers in CAM.",
                tiny_faces.len()
            ),
            face.evidence.clone(),
        );
    }
    if let Some(edge) = sliver_edges.first() {
        add_finding(
            "sliver_edges",
            Verdict::Warnings,
            format!("{} edges are shorter than 0.05 mm.", sliver_edges.len()),
            edge.length.evidence.clone(),
        );
    }
    let health = Health {
        bbox,
        volume_mm3: if manifold && planar_faults.is_empty() && units.mm_per_step_unit.is_some() {
            part.volume_centroid()
                .map(|(v, _)| v)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(rounded)
        } else {
            None
        },
        units,
        solid_count,
        closed,
        manifold,
        planar_loop_fault_face_ids: planar_faults,
        failed_tessellation_face_ids: mesh.missing.clone(),
        limited_tessellation_face_ids: mesh.limited.clone(),
        tiny_faces,
        sliver_edges,
        evidence: model_evidence.clone(),
    };

    let reachability = mesh.reachability(&centroids, center);
    let mut inventory = features::inventory(loaded, &analysis, &reachability);
    for feature in &mut inventory.features {
        mesh.feature_access(feature, &reachability);
    }
    let [wall, floor] = mesh.thickness(&inventory.floors);
    let thickness = Thickness {
        wall,
        floor,
        thin_wall_below_mm: rounded(options.thin_wall_below_mm),
        thin_floor_below_mm: rounded(options.thin_floor_below_mm),
    };
    for (code, kind, measurement, limit) in [
        (
            "thin_wall",
            "wall",
            &thickness.wall,
            thickness.thin_wall_below_mm,
        ),
        (
            "thin_floor",
            "floor",
            &thickness.floor,
            thickness.thin_floor_below_mm,
        ),
    ] {
        if let Some(m) = measurement
            && m.value_mm < limit
        {
            add_finding(
                code,
                Verdict::Warnings,
                format!(
                    "The thinnest sampled {kind} is {} mm. Plan for deflection.",
                    m.value_mm
                ),
                m.evidence.clone(),
            );
        }
    }
    if let Some(corner) = inventory
        .corners
        .vertical
        .first()
        .filter(|c| c.radius_mm == 0.0)
    {
        let count = inventory.sharp_corner_count;
        add_finding(
            "sharp_inside_corners",
            Verdict::Warnings,
            format!(
                "Found {count} sharp inside {} (R0). Check the drawing for corner relief, dogbones or EDM.",
                if count == 1 { "corner" } else { "corners" }
            ),
            corner.evidence.clone(),
        );
    }
    if let Some(location) = reachability.undercut_faces.first() {
        add_finding(
            "six_axis_inaccessible",
            Verdict::Warnings,
            format!(
                "{} faces have no sampled access from the six axis directions.",
                reachability.undercut_faces.len()
            ),
            Evidence {
                location: location.clone(),
                ..reachability.evidence.clone()
            },
        );
    }
    let setup = setup::plan(&inventory.features, &analysis.faces, bbox, &reachability);
    let has_sharp_corners = |feature: &Feature| {
        inventory
            .sharp_recesses
            .contains(&feature.positioned_fingerprint)
    };
    let tool_fits: Vec<_> = inventory
        .features
        .iter()
        .map(|feature| {
            let thread = inventory
                .holes
                .iter()
                .find(|hole| hole.positions.iter().any(|p| p.feature_id == feature.id))
                .and_then(|hole| hole.thread_guess.as_ref());
            tools::check(feature, library, thread, has_sharp_corners(feature))
        })
        .collect();
    if let Some(first) = tool_fits.iter().find(|f| f.status == FitStatus::NoTool) {
        let count = tool_fits
            .iter()
            .filter(|f| f.status == FitStatus::NoTool)
            .count();
        add_finding(
            "missing_tools",
            Verdict::Blockers,
            format!("{count} features need a different tool. {}", first.note),
            first.evidence.clone(),
        );
    }
    let mut review_fits = tool_fits
        .iter()
        .filter(|fit| fit.status == FitStatus::NeedsReview);
    let review_count = review_fits.clone().count();
    if let Some(first) = review_fits.next() {
        add_finding(
            "tool_fit_review",
            Verdict::Warnings,
            format!(
                "Check corner cleanup, approach, or reach for {review_count} cutter {}.",
                if review_count == 1 { "fit" } else { "fits" }
            ),
            first.evidence.clone(),
        );
    }
    if !setup.remaining_feature_ids.is_empty() {
        add_finding(
            "setup_review",
            Verdict::Warnings,
            format!(
                "{} primary features need an approach check after the suggested setups.",
                setup.remaining_feature_ids.len()
            ),
            setup.evidence.clone(),
        );
    }
    let source = loaded
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("STEP part")
        .to_owned();
    findings.sort_by(|a, b| b.severity.cmp(&a.severity));
    let verdict = findings.first().map_or(Verdict::Ok, |f| f.severity);
    let mut headline: Vec<_> = findings
        .iter()
        .filter(|f| f.severity == Verdict::Blockers)
        .take(2)
        .map(|f| f.message.clone())
        .collect();
    if let Some(f) = findings.iter().find(|f| f.code == "sharp_inside_corners") {
        headline.push(f.message.clone());
    }
    if let Some(finishing) = features::finishing_summary(loaded, &inventory.features) {
        headline.push(finishing);
    }
    if let Some(second) = &setup.second {
        headline.push(second.reason.clone());
    }
    if let Some(f) = findings
        .iter()
        .find(|f| f.code == "thin_wall" || f.code == "thin_floor")
    {
        headline.push(f.message.clone());
    }
    if let Some(pocket) = &inventory.deepest {
        headline.push(format!(
            "The deepest pocket is {} mm deep and {} mm wide at its {} opening.",
            pocket.depth_mm,
            pocket.opening_width_mm,
            pocket.direction.label()
        ));
    }
    if let Some(corner) = inventory
        .corners
        .vertical
        .first()
        .filter(|c| c.radius_mm > 0.0)
    {
        headline.push(format!("The smallest vertical inside radius is {} mm. Use a cutter no larger than {} mm there.",
            corner.radius_mm, corner.max_tool_diameter_mm));
    }
    let sharp_fit = inventory
        .features
        .iter()
        .zip(&tool_fits)
        .find(|(feature, fit)| has_sharp_corners(feature) && fit.status == FitStatus::NeedsReview)
        .map(|(_, fit)| &fit.note);
    for f in &findings {
        if headline.len() >= 5 {
            break;
        }
        let message = if f.code == "tool_fit_review" && review_count == 1 {
            sharp_fit.unwrap_or(&f.message)
        } else {
            &f.message
        };
        if !headline.contains(message) {
            headline.push(message.clone());
        }
    }
    let [x, y, z] = bbox.size_mm;
    headline.push(format!("The part measures {x} × {y} × {z} mm."));
    if headline.len() < 3 {
        headline.push(setup.first.reason.clone());
    }
    let hole_count: usize = inventory
        .holes
        .iter()
        .filter(|h| !h.circular_pocket)
        .map(|h| h.count)
        .sum();
    if hole_count > 0 {
        headline.push(format!("The model has {hole_count} recognised holes."));
    }
    if headline.len() < 3 && manifold {
        headline.push(format!(
            "The geometry contains {solid_count} closed solid{}.",
            if solid_count == 1 { "" } else { "s" }
        ));
    }
    headline.truncate(5);
    Ok(Report {
        schema_version: 1,
        summary: Summary {
            verdict,
            findings: headline,
        },
        source,
        health,
        corners: inventory.corners,
        deepest_pocket: inventory.deepest,
        thickness,
        holes: inventory.holes,
        reachability,
        setup,
        features: inventory.features,
        tool_fits,
        findings,
    })
}
