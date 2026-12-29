//! Separate bracketed interior heights from contacts on trim edges.

use chipwise_geom::Point3;
use rayon::prelude::*;

use super::{BISECTIONS, MIN_CRESTS, RidgeOptions, RidgeProbe, RidgeReport, WORST_QUANTILE};

/// Finite sampling of linked cuts. Neither the number of attempts nor
/// the fraction of successful probes measures the area covered.
#[derive(Debug, Clone, PartialEq)]
pub struct CrestSurvey {
    /// Statistics for at least 16 interior brackets.
    pub interior: Option<RidgeReport>,
    /// Number of interior brackets, including small populations.
    pub crests: usize,
    /// Probes touching an open edge, face boundary or sharp fold.
    pub edge_samples: usize,
    /// Largest apparent rise in those probes, in mm. At an edge the
    /// surface normal can be ambiguous. This is not an interior crest.
    pub edge_max_mm: Option<f64>,
    /// Attempts including edge samples and unbracketed transects.
    pub stations: usize,
    /// Continuous cut runs outside the survey budget.
    pub unsampled_runs: usize,
}

impl RidgeProbe<'_> {
    /// Measure crests along transects started from cutting moves.
    pub fn measure(&self) -> Option<RidgeReport> {
        self.sample(false).interior
    }

    /// Sample inter-pass crests above a linear baseline between neighboring
    /// contact heights. Use pass identifiers where available so a short
    /// zigzag turn cannot merge adjacent rows into one pass. Only linked
    /// cutting motion and the supplied mesh are measured. Stations without
    /// two contacts are unmeasured, including at trims and skipped cuts.
    /// An interior statistic needs 16 brackets. This is neither an area
    /// coverage test nor a bound on the posted or machined finish.
    pub fn survey_crest(&self) -> CrestSurvey {
        self.sample(true)
    }

    fn sample(&self, relative: bool) -> CrestSurvey {
        let RidgeOptions {
            radius_mm: radius,
            allowance_mm: allowance,
            limit_mm: limit,
            ..
        } = self.options;
        // Expected stepover on a plane at the limit sets the transect step.
        let h = limit.min(radius);
        let stepover = 2.0 * (2.0 * radius * h - h * h).sqrt();
        let step = (stepover / 6.0).max(1e-3);
        let max_steps = ((2.0 * radius / step).ceil() as usize).clamp(8, 160);
        let (stations, unsampled_runs) = if relative {
            self.paired_stations(step)
        } else {
            self.legacy_stations(step)
        };

        let samples: Vec<_> = stations
            .par_iter()
            .filter_map(|&(index, t, left)| {
                self.transect(index, t, left, step, max_steps, relative)
            })
            .collect();
        let mut crests = Vec::new();
        let mut edge_max_mm: Option<f64> = None;
        for &(height, point, edge) in &samples {
            if edge {
                edge_max_mm = Some(edge_max_mm.unwrap_or_default().max(height));
            } else {
                crests.push((if relative { height } else { height - allowance }, point));
            }
        }
        CrestSurvey {
            interior: summarize(&crests, stations.len(), unsampled_runs),
            crests: crests.len(),
            edge_samples: samples.len() - crests.len(),
            edge_max_mm,
            stations: stations.len(),
            unsampled_runs,
        }
    }

    // Closest-point queries on a trim may supply either face winding.
    // Use the final intersection resolution, not a threshold on the reading.
    // Check both contacts too. A shared tessellation edge in one continuous
    // source face is not itself a trim.
    pub(super) fn on_boundary(&self, p: Point3, step: f64) -> bool {
        let eps = 2.0 * step / (1 << BISECTIONS) as f64;
        let Some(hit) = self.bvh.closest_point(p, eps) else {
            return true;
        };
        let mesh = self.bvh.mesh();
        let vertices = mesh.triangles()[hit.triangle as usize];
        for j in 0..3 {
            let u = vertices[j];
            let v = vertices[(j + 1) % 3];
            let a = mesh.vertices()[u as usize];
            let d = mesh.vertices()[v as usize] - a;
            let t = ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
            if p.distance(a + t * d) > eps {
                continue;
            }
            let edges = mesh.incident_edges(u);
            let Some(edge) = edges.iter().find(|e| e.vertices.contains(&v)) else {
                return true;
            };
            if edge.uses.len() != 2
                || edge.uses.iter().any(|e| {
                    mesh.face_of()[e.triangle as usize] != hit.face
                        || mesh
                            .triangle_normal(e.triangle)
                            .is_none_or(|n| n.get().dot(hit.normal.get()) <= 0.0)
                })
            {
                return true;
            }
        }
        false
    }
}

fn summarize(
    crests: &[(f64, Point3)],
    stations: usize,
    unsampled_runs: usize,
) -> Option<RidgeReport> {
    if crests.len() < MIN_CRESTS {
        return None;
    }
    let mut heights: Vec<f64> = crests.iter().map(|c| c.0).collect();
    heights.sort_by(f64::total_cmp);
    let (max_mm, max_at) = crests
        .iter()
        .copied()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
    let worst_mm = if heights.len() >= 100 {
        heights[((heights.len() - 1) as f64 * WORST_QUANTILE).round() as usize]
    } else {
        max_mm
    };
    Some(RidgeReport {
        crests: heights.len(),
        worst_mm,
        p95_mm: heights[((heights.len() - 1) as f64 * 0.95).round() as usize],
        max_mm,
        mean_mm: heights.iter().sum::<f64>() / heights.len() as f64,
        max_at,
        stations,
        unsampled_runs,
    })
}
