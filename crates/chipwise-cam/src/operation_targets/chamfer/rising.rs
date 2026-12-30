//! Lift the projected wall from the two surfaces of a selected, mated trim.
//! Never infer the wall radius or the receiver's slope from display chords.
use super::SurfaceTargets;
use crate::region::{Projection, Source};
use chipwise_geom::{
    FaceId, Point3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_ops_prismatic::chamfer::Receiver;
use haecceity::geom::Surface;
use serde_json::{Value, json};

pub(super) fn picked(surface: &SurfaceTargets<'_>, ids: &[(usize, bool)]) -> Vec<Value> {
    if ids.is_empty() {
        return Vec::new();
    }
    let Ok(source) = Source::new(surface.part) else {
        return Vec::new();
    };
    ids.iter()
        .filter_map(|&(id, qualified)| {
            let &[a, b] = surface
                .part
                .model
                .as_ref()?
                .edge_faces()
                .get(id)?
                .as_slice()
            else {
                return None;
            };
            [(a, b), (b, a)]
                .into_iter()
                .find_map(|(wall, top)| resolve(surface, &source, id, wall, top, qualified))
        })
        .collect()
}

fn resolve(
    surface: &SurfaceTargets<'_>,
    source: &Source<'_>,
    id: usize,
    wall: usize,
    top: usize,
    qualified: bool,
) -> Option<Value> {
    if top == wall {
        return None;
    }
    let wall_id = FaceId(wall as u32);
    let top_id = FaceId(top as u32);
    let wall_face = source.face(wall_id).ok()?;
    let top_face = source.face(top_id).ok()?;
    let transform = crate::plan::setup_transform(surface.setup).ok()?;
    let point = |p| Point3::from_array(transform(p));
    let vector = |v| (point(v) - point([0.; 3])).normalize();
    let center = match &wall_face.surface {
        Surface::Plane { frame } if vector(frame.z).z.abs() < 1e-8 => None,
        Surface::Cylinder { frame, radius } if vector(frame.z).truncate().length() < 1e-8 => {
            Some((point(frame.origin).truncate(), *radius))
        }
        _ => return None,
    };
    let placed = surface.part.model.as_ref()?.source.geometry().ok()?;
    let span = source.rim_span(id, top_id).ok()?;
    let opposite = source.rim_span(id, wall_id).ok()?;
    if source.mate(span).ok()?? != opposite {
        return None;
    }
    let vertices = source.edge(span).vertices;
    let projection = Projection::new(None, surface.finish_mm).ok()?;
    let trim = source.trace(&[span], projection).ok()?;
    let mid = match trim.as_slice() {
        [a, b] => a.lerp(*b, 0.5).to_array(),
        _ => trim.get(trim.len() / 2)?.to_array(),
    };
    let normal = vector(placed.normal_at_point(top, mid)?);
    if normal.z <= 0. {
        return None;
    }
    let receiver = match &top_face.surface {
        Surface::Plane { frame } => Receiver::Plane {
            origin: point(frame.origin),
            normal,
        },
        Surface::Cylinder { frame, radius } if !top_face.reversed => Receiver::Cylinder {
            origin: point(frame.origin),
            axis: vector(frame.z),
            radius: *radius,
        },
        _ => return None,
    };
    if receiver.is_level() && !qualified {
        return None;
    }
    let local: Vec<_> = trim.iter().map(|p| point(p.to_array())).collect();
    let mut start = local.first()?.truncate();
    let mut end = local.last()?.truncate();
    let wall_normal = vector(placed.normal_at_point(wall, mid)?);
    // A positively oriented trim of the upward face keeps that face
    // on the left. On a convex rim the wall points to the right. If
    // it points left we are at a reentrant foot, not a sharp lip.
    let arc = if let Some((c, r)) = center {
        let external = wall_normal.truncate().dot(point(mid).truncate() - c) > 0.;
        let mut sweep = 0.;
        for pair in local.windows(2) {
            let a = pair[0].truncate() - c;
            let b = pair[1].truncate() - c;
            let delta = chipwise_trig::atan2(a.perp_dot(b), a.dot(b));
            if sweep * delta < 0. || delta.abs() >= std::f64::consts::PI {
                return None;
            }
            sweep += delta;
        }
        if sweep.abs() > std::f64::consts::TAU + 1e-7 || sweep.abs() < 1e-8 {
            return None;
        }
        if (sweep > 0.) != external {
            return None;
        }
        start = c + (start - c).try_normalize()? * r;
        end = if vertices.0 == vertices.1 {
            start
        } else {
            c + (end - c).try_normalize()? * r
        };
        Some((c, sweep))
    } else {
        if (end - start).perp().dot(wall_normal.truncate()) >= 0. {
            return None;
        }
        None
    };
    // The fitted support must explain the actual trim within its
    // tessellation share, independently of the display mesh.
    let residual = ToleranceBudget::finishing()
        .scaled_to(surface.finish_mm)
        .ok()?
        .share(ToleranceStage::Tessellation)
        / 4.;
    let mut low = f64::INFINITY;
    for p in local {
        let xy = p.truncate();
        let error = if let Some((c, r)) = center {
            (xy.distance(c) - r).abs()
        } else {
            (xy - start).dot(wall_normal.truncate()).abs()
        };
        if error > residual || (receiver.height(xy)?.0 - p.z).abs() > residual {
            return None;
        }
        low = low.min(p.z);
    }
    let key = id.to_string();
    Some(
        json!({"kind":"edge_chamfer","target_filter":"edgeSelection","modeled":false,
        "top_z":low,"edge_ids":[key],"faces":[wall,top],"receiver":receiver,
        "chamfer_paths":[{"rising":!receiver.is_level(),"edge_id":key,"start":start,"end":end,"arc":arc,"faces":[wall,top]}]}),
    )
}
