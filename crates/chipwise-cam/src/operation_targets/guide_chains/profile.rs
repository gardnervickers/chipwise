//! Preserve the underlying STEP circle when the display mesh samples it as chords.
use crate::{GeometryChain, Part};
use chipwise_geom::{Point2, plane2d::Contour2};

pub(super) fn bulges(
    part: &Part,
    chain: &GeometryChain,
    points: &[[f64; 3]],
    transform: &impl Fn([f64; 3]) -> [f64; 3],
) -> Result<Vec<[f64; 3]>, String> {
    let mut edges = part.geometry_chain(&chain.edges, false)?.edges;
    if chain.reversed {
        edges.reverse();
    }
    let mut at: usize = 0;
    let mut result = Vec::new();
    for edge in &edges {
        let id: usize = edge["edge-".len()..]
            .parse()
            .map_err(|_| "Invalid guide edge ID.")?;
        let segments = part.mesh["edges"][id]
            .as_array()
            .ok_or("Missing STEP edge samples.")?
            .len()
            / 3
            - 1;
        let samples = &points[at..=at + segments];
        at += segments;
        let circle = &part.mesh["chamfer_edges"][id]["circle"];
        if let Some(c) = circle.get("center") {
            let center = transform(
                serde_json::from_value(c.clone())
                    .map_err(|e| format!("Invalid STEP arc center: {e}"))?,
            );
            let center = Point2::new(center[0], center[1]);
            let xy = |p: &[f64; 3]| Point2::new(p[0], p[1]);
            let from = xy(&samples[0]);
            let turn = samples
                .windows(2)
                .map(|pair| {
                    let (a, b) = (xy(&pair[0]) - center, xy(&pair[1]) - center);
                    chipwise_trig::atan2(a.perp_dot(b), a.dot(b))
                })
                .sum::<f64>();
            let sweep = circle["sweep"]
                .as_f64()
                .ok_or("Missing STEP arc sweep.")?
                .abs()
                .copysign(turn);
            if (sweep - turn).abs() > 1e-3 {
                return Err("The STEP arc does not agree with the picked guide samples.".into());
            }
            let pieces = (sweep.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.) as usize;
            for i in 0..pieces {
                let angle = sweep * i as f64 / pieces as f64;
                let d = from - center;
                let (sin, cos) = chipwise_trig::sin_cos(angle);
                let p = center + d * cos + d.perp() * sin;
                result.push([p.x, p.y, chipwise_trig::tan(sweep / (4. * pieces as f64))]);
            }
        } else {
            result.extend(samples[..segments].iter().map(|p| [p[0], p[1], 0.]));
        }
    }
    if !chain.closed {
        let p = points[at];
        result.push([p[0], p[1], 0.]);
    }
    if chain.has_extensions() {
        let contour = Contour2::from_bulges(&result, false, 1e-6).map_err(|e| e.to_string())?;
        if chain.start_extension > 0. {
            let p = contour.point_at(0.)
                - contour.tangent_at(0.).map_err(|e| e.to_string())?.get() * chain.start_extension;
            result.insert(0, [p.x, p.y, 0.]);
        }
        if chain.end_extension > 0. {
            let s = contour.length();
            let p = contour.point_at(s)
                + contour.tangent_at(s).map_err(|e| e.to_string())?.get() * chain.end_extension;
            result.push([p.x, p.y, 0.]);
        }
    }
    Ok(result)
}
